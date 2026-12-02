// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The MySQL dialect (`sqleq::Dialect::MySql`, `sqleq-frontend --dialect mysql`): what it lowers,
//! how the plan differs from the one PostgreSQL's reading of the same text makes, and what it
//! refuses by name.
//!
//! The dialect is sound by refusal (`src/mysql.rs`): a pair goes through PostgreSQL's lowering only
//! where MySQL 8.4 gives the text the same meaning. So the tests come in three kinds. A pair of the
//! shared subset lowers, and to the plan PostgreSQL makes of the same pair spelled its way. A pair
//! MySQL reads otherwise than PostgreSQL in a way the plan can state (the place of NULLs in an
//! order, a string in double quotes, a column name in another case) lowers to the plan of that other
//! reading. And everything else is refused, each refusal naming what was not read.
//!
//! What MySQL makes of each pair is not checked here: that is the fuzz axis, on a MySQL server, over
//! the pinned pairs in `tests/pairs-mysql`.

use serde_json::Value;
use sqleq::{lower_with, lower_with_dialect, CatalogSource, Dialect, FrontendError};

/// Two tables as MySQL declares them: names in backticks and in mixed case, MySQL's integer and
/// string types, `DATETIME`, a key written as an index.
const MY_DDL: &str = "
CREATE TABLE `Emp` (
  `Id` INT NOT NULL,
  `Name` VARCHAR(255),
  `Dept` INT,
  `Salary` DECIMAL(10,2),
  `Hired` DATE,
  `Seen` DATETIME,
  PRIMARY KEY (`Id`)
);
CREATE TABLE Dept (id INT PRIMARY KEY, name VARCHAR(50) NOT NULL UNIQUE, KEY (name));
";

/// The same two tables as PostgreSQL declares them, under the names the MySQL reading hands on: a
/// table's as written, a column's in lower case.
const PG_DDL: &str = r#"
CREATE TABLE "Emp" (
  "id" INT NOT NULL,
  "name" VARCHAR(255),
  "dept" INT,
  "salary" NUMERIC(10,2),
  "hired" DATE,
  "seen" TIMESTAMP,
  PRIMARY KEY ("id")
);
CREATE TABLE "Dept" ("id" INT NOT NULL, "name" VARCHAR(50) NOT NULL, PRIMARY KEY ("id"), UNIQUE ("name"));
"#;

fn mysql_over(ddl: &str, a: &str, b: &str) -> Result<Value, FrontendError> {
    lower_with_dialect(&format!("{ddl}\n{a};\n{b};\n"), CatalogSource::Declared, Dialect::MySql)
}

fn mysql(a: &str, b: &str) -> Result<Value, FrontendError> {
    mysql_over(MY_DDL, a, b)
}

fn postgres(a: &str, b: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{PG_DDL}\n{a};\n{b};\n"), CatalogSource::Declared)
}

/// The plan's two queries: what a prover reads of the pair.
fn queries(plan: &Value) -> &Value {
    &plan["queries"]
}

/// The refusal of the pair, which must be one: its kind and its text.
#[track_caller]
fn refusal(a: &str, b: &str) -> (&'static str, String) {
    refusal_of(mysql(a, b), a)
}

#[track_caller]
fn refusal_of(got: Result<Value, FrontendError>, a: &str) -> (&'static str, String) {
    match got {
        Ok(_) => panic!("lowered, and should have been refused: {a}"),
        Err(FrontendError::Parse(m)) => ("parse", m),
        Err(FrontendError::Unsupported(m)) => ("unsupported", m),
        Err(FrontendError::Schema(m)) => ("schema", m),
        Err(FrontendError::ParameterMisaligned(m)) => ("parameter-misaligned", m),
    }
}

/// The pair is refused as `unsupported`, for a reason that says `fragment`.
#[track_caller]
fn refused(a: &str, b: &str, fragment: &str) {
    let (kind, why) = refusal(a, b);
    assert_eq!(kind, "unsupported", "{a}: {why}");
    assert!(why.contains(fragment), "{a}\n  refused for: {why}\n  expected to say: {fragment}");
}

/// Pairs of the shared subset, as (MySQL's spelling, PostgreSQL's spelling) of each side. MySQL's
/// spelling uses what only it has where that changes nothing: backticks, any case for a column, a
/// string in double quotes.
const SHARED: &[[(&str, &str); 2]] = &[
    [
        ("SELECT ID FROM Emp WHERE DEPT = 1", r#"SELECT "id" FROM "Emp" WHERE "dept" = 1"#),
        ("SELECT `id` FROM `Emp` WHERE 1 = `Dept`", r#"SELECT "id" FROM "Emp" WHERE 1 = "dept""#),
    ],
    [
        (
            "SELECT e.name FROM Emp e JOIN Dept d ON e.dept = d.id",
            r#"SELECT "e"."name" FROM "Emp" "e" JOIN "Dept" "d" ON "e"."dept" = "d"."id""#,
        ),
        (
            "SELECT e.name FROM Dept d INNER JOIN Emp e ON d.id = e.dept",
            r#"SELECT "e"."name" FROM "Dept" "d" INNER JOIN "Emp" "e" ON "d"."id" = "e"."dept""#,
        ),
    ],
    [
        ("SELECT name FROM Emp WHERE name = \"bob\"", r#"SELECT "name" FROM "Emp" WHERE "name" = 'bob'"#),
        ("SELECT name FROM Emp WHERE 'bob' = name", r#"SELECT "name" FROM "Emp" WHERE 'bob' = "name""#),
    ],
    [
        (
            "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept HAVING COUNT(*) > 1",
            r#"SELECT "dept", COUNT(*) AS "n" FROM "Emp" GROUP BY "dept" HAVING COUNT(*) > 1"#,
        ),
        (
            "SELECT dept, COUNT(id) AS n FROM Emp GROUP BY dept HAVING COUNT(id) > 1",
            r#"SELECT "dept", COUNT("id") AS "n" FROM "Emp" GROUP BY "dept" HAVING COUNT("id") > 1"#,
        ),
    ],
    [
        (
            "SELECT id FROM Emp WHERE hired = DATE '2020-01-31'",
            r#"SELECT "id" FROM "Emp" WHERE "hired" = DATE '2020-01-31'"#,
        ),
        (
            "SELECT id FROM Emp WHERE seen > TIMESTAMP '2020-01-31 10:00:00'",
            r#"SELECT "id" FROM "Emp" WHERE "seen" > TIMESTAMP '2020-01-31 10:00:00'"#,
        ),
    ],
    [
        ("SELECT id FROM Emp WHERE salary > 1.5", r#"SELECT "id" FROM "Emp" WHERE "salary" > 1.5"#),
        ("SELECT id FROM Emp WHERE NOT salary <= 1.5", r#"SELECT "id" FROM "Emp" WHERE NOT "salary" <= 1.5"#),
    ],
    [
        (
            "SELECT id FROM Emp WHERE dept IN (SELECT id FROM Dept)",
            r#"SELECT "id" FROM "Emp" WHERE "dept" IN (SELECT "id" FROM "Dept")"#,
        ),
        (
            "SELECT e.id FROM Emp e WHERE EXISTS (SELECT 1 FROM Dept d WHERE d.id = e.dept)",
            r#"SELECT "e"."id" FROM "Emp" "e" WHERE EXISTS (SELECT 1 FROM "Dept" "d" WHERE "d"."id" = "e"."dept")"#,
        ),
    ],
    [
        (
            "SELECT CASE WHEN salary > 10 THEN 'hi' ELSE 'lo' END AS band FROM Emp",
            r#"SELECT CASE WHEN "salary" > 10 THEN 'hi' ELSE 'lo' END AS "band" FROM "Emp""#,
        ),
        (
            "SELECT COALESCE(name, 'none') AS band FROM Emp WHERE name LIKE 'a%' OR name IS NULL",
            r#"SELECT COALESCE("name", 'none') AS "band" FROM "Emp" WHERE "name" LIKE 'a%' OR "name" IS NULL"#,
        ),
    ],
    [
        (
            "SELECT id FROM Emp UNION SELECT id FROM Dept",
            r#"SELECT "id" FROM "Emp" UNION SELECT "id" FROM "Dept""#,
        ),
        (
            "SELECT id FROM Dept UNION ALL SELECT id + 1 FROM Emp",
            r#"SELECT "id" FROM "Dept" UNION ALL SELECT "id" + 1 FROM "Emp""#,
        ),
    ],
    [
        (
            "WITH c AS (SELECT id, dept FROM Emp WHERE dept BETWEEN 1 AND 3) SELECT x.id FROM c x",
            r#"WITH "c" AS (SELECT "id", "dept" FROM "Emp" WHERE "dept" BETWEEN 1 AND 3) SELECT "x"."id" FROM "c" "x""#,
        ),
        (
            "SELECT x.id FROM (SELECT id, dept FROM Emp) x WHERE x.dept >= 1 AND x.dept <= 3",
            r#"SELECT "x"."id" FROM (SELECT "id", "dept" FROM "Emp") "x" WHERE "x"."dept" >= 1 AND "x"."dept" <= 3"#,
        ),
    ],
    [
        (
            "SELECT e.* FROM Emp e LEFT JOIN Dept d ON e.dept = d.id WHERE d.id IS NULL",
            r#"SELECT "e".* FROM "Emp" "e" LEFT JOIN "Dept" "d" ON "e"."dept" = "d"."id" WHERE "d"."id" IS NULL"#,
        ),
        (
            "SELECT * FROM Emp e WHERE NOT EXISTS (SELECT 1 FROM Dept d WHERE e.dept = d.id)",
            r#"SELECT * FROM "Emp" "e" WHERE NOT EXISTS (SELECT 1 FROM "Dept" "d" WHERE "e"."dept" = "d"."id")"#,
        ),
    ],
    [
        (
            "SELECT COUNT(DISTINCT dept) AS n, SUM(salary) AS s, MIN(hired) AS h FROM Emp",
            r#"SELECT COUNT(DISTINCT "dept") AS "n", SUM("salary") AS "s", MIN("hired") AS "h" FROM "Emp""#,
        ),
        (
            "SELECT COUNT(DISTINCT dept) AS n, SUM(salary) AS s, MIN(hired) AS h FROM Emp WHERE TRUE",
            r#"SELECT COUNT(DISTINCT "dept") AS "n", SUM("salary") AS "s", MIN("hired") AS "h" FROM "Emp" WHERE TRUE"#,
        ),
    ],
];

#[test]
fn a_pair_of_the_shared_subset_lowers_to_the_plan_postgres_makes_of_it() {
    for [(my_a, pg_a), (my_b, pg_b)] in SHARED {
        let my = mysql(my_a, my_b).unwrap_or_else(|e| panic!("{my_a}\n{my_b}\n  refused: {e}"));
        let pg = postgres(pg_a, pg_b).unwrap_or_else(|e| panic!("{pg_a}\n{pg_b}\n  refused: {e}"));
        assert_eq!(queries(&my), queries(&pg), "{my_a}\n{my_b}");
        assert_eq!(my["schemas"], pg["schemas"], "{my_a}");
    }
}

#[test]
fn the_plan_names_its_dialect_and_postgres_plans_do_not() {
    let [(my_a, pg_a), (my_b, pg_b)] = SHARED[0];
    assert_eq!(mysql(my_a, my_b).unwrap()["dialect"], "mysql");
    let pg = postgres(pg_a, pg_b).unwrap();
    assert!(pg.get("dialect").is_none(), "a PostgreSQL plan is the plan it always was");
    // Asked for by name, PostgreSQL is the same lowering.
    let named = lower_with_dialect(&format!("{PG_DDL}\n{pg_a};\n{pg_b};\n"), CatalogSource::Declared, Dialect::Postgres);
    assert_eq!(named.unwrap(), pg);
}

/// The dialect is entered for one lowering and left after it, refused or not: a PostgreSQL pair
/// lowered next on the same thread is read as PostgreSQL.
#[test]
fn the_dialect_does_not_outlive_its_lowering() {
    let [(_, pg_a), (_, pg_b)] = SHARED[2];
    let before = postgres(pg_a, pg_b).unwrap();
    mysql("SELECT id FROM Emp", "SELECT id FROM Emp WHERE TRUE").unwrap();
    assert_eq!(postgres(pg_a, pg_b).unwrap(), before);
    refused("SELECT id / 2 AS h FROM Emp", "SELECT id AS h FROM Emp", "`/`");
    assert_eq!(postgres(pg_a, pg_b).unwrap(), before);
    // To PostgreSQL the untyped literal '1' takes the type of what it meets; had the MySQL reading
    // stayed entered, this would be a conversion, and refused.
    postgres(r#"SELECT "id" FROM "Emp" WHERE "id" = '1'"#, r#"SELECT "id" FROM "Emp" WHERE "id" = 1"#).unwrap();
}

/// MySQL sorts a NULL below every value: first in an ascending order, last in a descending one.
/// PostgreSQL's default is the other way round, so the plan is the one PostgreSQL makes when told.
#[test]
fn an_order_puts_nulls_where_mysql_does() {
    let my = |order: &str| {
        let q = format!("SELECT id FROM Emp ORDER BY {order} LIMIT 3");
        mysql(&q, &q).unwrap()
    };
    let pg = |order: &str| {
        let q = format!(r#"SELECT "id" FROM "Emp" ORDER BY {order} LIMIT 3"#);
        postgres(&q, &q).unwrap()
    };
    assert_eq!(queries(&my("dept")), queries(&pg(r#""dept" NULLS FIRST"#)));
    assert_eq!(queries(&my("dept ASC")), queries(&pg(r#""dept" ASC NULLS FIRST"#)));
    assert_eq!(queries(&my("dept DESC")), queries(&pg(r#""dept" DESC NULLS LAST"#)));
    assert_eq!(queries(&my("dept DESC, id")), queries(&pg(r#""dept" DESC NULLS LAST, "id" NULLS FIRST"#)));
    // And not the plan of PostgreSQL's own default.
    assert_ne!(queries(&my("dept")), queries(&pg(r#""dept""#)));
    assert_ne!(queries(&my("dept DESC")), queries(&pg(r#""dept" DESC"#)));
    // MySQL has no way to say it.
    refused("SELECT id FROM Emp ORDER BY dept NULLS LAST LIMIT 3", "SELECT id FROM Emp ORDER BY dept LIMIT 3", "NULLS");
}

/// A column name is matched in any case, a table name exactly: `lower_case_table_names = 0`, which
/// is what the reference server holds.
#[test]
fn a_column_is_named_in_any_case_and_a_table_exactly() {
    let a = mysql("SELECT NAME, e.DePt FROM Emp e", "SELECT name, E.dept FROM Emp E").unwrap();
    assert_eq!(a["dialect"], "mysql");
    let (kind, why) = refusal("SELECT id FROM emp", "SELECT id FROM Emp");
    assert_eq!(kind, "schema", "{why}");
    assert!(why.contains("unknown table emp"), "{why}");
    // An alias of a table is a table's name: `E` is not `e`.
    let (kind, why) = refusal("SELECT e.id FROM Emp E", "SELECT id FROM Emp");
    assert_eq!(kind, "schema", "{why}");
    // A WITH name that differs from a table's only in case is not read at all.
    refused("WITH emp AS (SELECT id FROM Emp) SELECT id FROM emp", "SELECT id FROM Emp", "in another case");
}

/// MySQL names a select item that is not a column after its text; PostgreSQL names a call after its
/// function, and the rest `?column?`. A reference by PostgreSQL's name must not resolve, and an item
/// whose MySQL name is one a query can say is not read without an alias.
#[test]
fn an_unaliased_item_has_no_name_the_query_can_say() {
    let (kind, why) = refusal("SELECT x.max FROM (SELECT MAX(id) FROM Emp) x", "SELECT MAX(id) FROM Emp");
    assert_eq!(kind, "schema", "{why}");
    let (kind, why) = refusal("SELECT x.`coalesce` FROM (SELECT COALESCE(dept, 0) FROM Emp) x", "SELECT 1 FROM Emp");
    assert_eq!(kind, "schema", "{why}");
    // With an alias it is a column like any other, and the unaliased item still lowers.
    mysql("SELECT x.m FROM (SELECT MAX(id) AS m FROM Emp) x", "SELECT MAX(id) FROM Emp").unwrap();
    mysql("SELECT 1, id + 1, CASE WHEN id = 1 THEN 2 ELSE 3 END FROM Emp", "SELECT 1, 1 + id, 3 FROM Emp").unwrap();

    // MySQL names the string 'dept' dept, NULL NULL and TRUE TRUE: `ORDER BY dept` then sorts by
    // the string, where the plan would sort by the column.
    for item in ["'dept'", "\"dept\"", "NULL", "TRUE", "('dept')"] {
        refused(
            &format!("SELECT id, {item} FROM Emp ORDER BY dept, id LIMIT 1"),
            "SELECT id, 1 AS one FROM Emp ORDER BY dept, id LIMIT 1",
            "without an alias: MySQL names it after its text",
        );
    }
    mysql("SELECT id, 'dept' AS d FROM Emp ORDER BY dept, id LIMIT 1", "SELECT id, 'dept' AS d FROM Emp ORDER BY dept, id LIMIT 1")
        .unwrap();

    // A column in parentheses is named as the column is, to MySQL and to the plan.
    let bare = mysql("SELECT x.dept FROM (SELECT dept FROM Emp) x", "SELECT e.dept FROM Emp e").unwrap();
    let nested = mysql("SELECT x.dept FROM (SELECT ((dept)) FROM Emp) x", "SELECT e.dept FROM Emp e").unwrap();
    assert_eq!(queries(&nested), queries(&bare));
}

/// What MySQL computes otherwise than the plan's operator of the same name, or by rules the plan
/// does not state: each is refused by name, before or after the lowering.
#[test]
fn what_mysql_means_otherwise_is_refused() {
    let whole = "SELECT id FROM Emp";
    for (a, b, fragment) in [
        // Division of two integers is a decimal; the remainder and `DIV` are not read either.
        ("SELECT id FROM Emp WHERE id / 2 = 1", whole, "`/`"),
        ("SELECT id FROM Emp WHERE id % 2 = 1", whole, "`%`"),
        ("SELECT id FROM Emp WHERE id DIV 2 = 1", whole, "DIV"),
        ("SELECT id FROM Emp WHERE MOD(id, 2) = 1", whole, "the function MOD"),
        // `||` is OR, `&&` is AND, `!` binds tighter than NOT, `<=>` is null-safe equality.
        ("SELECT name || 'x' AS n FROM Emp", "SELECT name AS n FROM Emp", "`||`"),
        ("SELECT id FROM Emp WHERE id = 1 && dept = 1", whole, "`&&`"),
        ("SELECT id FROM Emp WHERE ! (id = 1)", whole, "`!`"),
        ("SELECT id FROM Emp WHERE dept <=> 1", whole, "`<=>`"),
        ("SELECT id FROM Emp WHERE id = 1 XOR dept = 1", whole, "XOR"),
        // A string against a number is compared as numbers, and a number against a string.
        ("SELECT id FROM Emp WHERE name = 1", whole, "a conversion from INTEGER to VARCHAR"),
        ("SELECT id FROM Emp WHERE id = '1'", whole, "a conversion from INTEGER to VARCHAR"),
        ("SELECT id FROM Emp WHERE id IN ('1', '2')", whole, "a conversion"),
        // A string against a date is compared as dates where MySQL can read one, and a `COALESCE`
        // of the two is a string. Only the typed literal is read.
        ("SELECT id FROM Emp WHERE hired = '2020-01-31'", whole, "a conversion from VARCHAR to DATE"),
        ("SELECT id FROM Emp WHERE seen < '2020-01-31 10:00:00'", whole, "a conversion from VARCHAR to TIMESTAMP"),
        ("SELECT COALESCE(hired, '2020-01-31') AS h FROM Emp", "SELECT hired AS h FROM Emp", "values of two kinds"),
        ("SELECT id FROM Emp WHERE hired = seen", whole, "MySQL"),
        ("SELECT id FROM Emp WHERE hired = DATE '2020-02-30'", whole, "of a day there is"),
        ("SELECT id FROM Emp WHERE hired = DATE '20200131'", whole, "DATE 'YYYY-MM-DD'"),
        ("SELECT id FROM Emp WHERE seen = TIMESTAMP '2020-01-31'", whole, "TIMESTAMP 'YYYY-MM-DD HH:MM:SS'"),
        // A number is a condition, true where it is not 0, and a condition is the integer 1 or 0.
        ("SELECT id FROM Emp WHERE dept", whole, "a value read as a condition"),
        ("SELECT id FROM Emp WHERE NOT dept", whole, "a value read as a condition"),
        ("SELECT id FROM Emp e JOIN Dept d ON d.id", whole, "a value read as a condition"),
        ("SELECT CASE WHEN dept THEN 1 ELSE 0 END AS c FROM Emp", "SELECT 1 AS c FROM Emp", "a value read as a condition"),
        ("SELECT salary > 10 AS rich FROM Emp", "SELECT salary >= 10 AS rich FROM Emp", "a condition read as a value"),
        ("SELECT SUM(dept = 1) AS n FROM Emp", "SELECT COUNT(*) AS n FROM Emp", "a condition read as a value"),
        ("SELECT id FROM Emp WHERE (salary > 10) = (dept > 1)", whole, "a condition read as a value"),
        ("SELECT id FROM Emp WHERE (dept = 1) + 1 = 2", whole, "a conversion from BOOLEAN to INTEGER"),
        ("SELECT id FROM Emp ORDER BY dept IS NULL, id LIMIT 1", "SELECT id FROM Emp ORDER BY id LIMIT 1", "a condition read as a value"),
        ("SELECT TRUE AS t FROM Emp", "SELECT 1 AS t FROM Emp", "a condition read as a value"),
        // A product of decimals is rounded past thirty digits after the point; `AVG` rounds too.
        ("SELECT salary * 2 AS d FROM Emp", "SELECT 2 * salary AS d FROM Emp", "`*` over anything but two integers"),
        ("SELECT AVG(salary) AS a FROM Emp", "SELECT AVG(salary) AS a FROM Emp WHERE TRUE", "the function AVG"),
        // The columns of a set operation, the results of a CASE, the arguments of COALESCE: MySQL
        // converts across kinds by its own rules.
        ("SELECT CASE WHEN id = 1 THEN name ELSE dept END AS c FROM Emp", "SELECT name AS c FROM Emp", "MySQL"),
        ("SELECT COALESCE(name, dept) AS c FROM Emp", "SELECT name AS c FROM Emp", "MySQL"),
        // MySQL's own functions, and PostgreSQL's under the same name, are not read.
        ("SELECT IFNULL(dept, 0) AS d FROM Emp", "SELECT COALESCE(dept, 0) AS d FROM Emp", "the function IFNULL"),
        ("SELECT IF(dept = 1, 1, 0) AS d FROM Emp", "SELECT 1 AS d FROM Emp", "the function IF"),
        ("SELECT CONCAT(name, 'x') AS n FROM Emp", "SELECT name AS n FROM Emp", "the function CONCAT"),
        ("SELECT LENGTH(name) AS n FROM Emp", "SELECT 1 AS n FROM Emp", "the function LENGTH"),
        ("SELECT ROUND(salary) AS n FROM Emp", "SELECT salary AS n FROM Emp", "the function ROUND"),
        ("SELECT CAST(id AS CHAR) AS n FROM Emp", "SELECT name AS n FROM Emp", "CAST"),
        ("SELECT id FROM Emp WHERE hired > DATE '2020-01-01' - INTERVAL 1 DAY", whole, "INTERVAL"),
        // Windows stay refused in both dialects.
        ("SELECT ROW_NUMBER() OVER (ORDER BY id) AS r FROM Emp", "SELECT id AS r FROM Emp", "ROW_NUMBER"),
        ("SELECT SUM(id) OVER () AS r FROM Emp", "SELECT id AS r FROM Emp", "window function SUM"),
        // An alias where MySQL may read it and PostgreSQL a column, or the other way round.
        (
            "SELECT dept, SUM(salary) AS s FROM Emp GROUP BY dept HAVING s > 10",
            "SELECT dept, SUM(salary) AS s FROM Emp GROUP BY dept HAVING SUM(salary) > 10",
            "the select alias s named in HAVING",
        ),
        (
            "SELECT id + 1 AS dept FROM Emp GROUP BY dept + 0, id",
            "SELECT id + 1 AS dept FROM Emp",
            "the select alias dept named in GROUP BY",
        ),
        (
            "SELECT id + 1 AS dept FROM Emp ORDER BY dept + 0 LIMIT 1",
            "SELECT id + 1 AS dept FROM Emp ORDER BY id LIMIT 1",
            "the select alias dept named in ORDER BY",
        ),
        // In a subquery of the select list MySQL reads an alias of that list, where PostgreSQL reads
        // a column of that name from a query further out.
        (
            "SELECT d.id, (SELECT COUNT(*) FROM (SELECT e.id AS name, (SELECT COUNT(*) FROM Dept d2 WHERE d2.name = name) AS n \
             FROM Emp e) x) AS k FROM Dept d",
            "SELECT d.id, 0 AS k FROM Dept d",
            "the select alias name named in a subquery of its select list",
        ),
        // `+` before a value is dropped: the key `+2` is the second select item, and the item `+dept`
        // is named dept.
        ("SELECT id, dept FROM Emp ORDER BY +2, id LIMIT 1", "SELECT id, dept FROM Emp ORDER BY id LIMIT 1", "a `+` before a value"),
        ("SELECT +dept FROM Emp", "SELECT dept FROM Emp", "a `+` before a value"),
        // HAVING with no GROUP BY and no aggregate filters the rows; it does not make one group.
        ("SELECT 1 AS one FROM Emp HAVING 1 = 1", "SELECT 1 AS one FROM Emp", "HAVING in a query with no GROUP BY and no aggregate"),
        (
            "SELECT 1 AS one FROM Emp HAVING (SELECT COUNT(*) FROM Dept) > 0",
            "SELECT 1 AS one FROM Emp",
            "HAVING in a query with no GROUP BY and no aggregate",
        ),
        // A whole number past a BIGINT and below 2^64 is unsigned, and IN compares it with a signed
        // value by its bits: -1 is IN (18446744073709551615).
        ("SELECT id FROM Emp WHERE id IN (9223372036854775808, dept)", whole, "the number 9223372036854775808"),
        ("SELECT id FROM Emp WHERE id IN (18446744073709551615, dept)", whole, "the number 18446744073709551615"),
        ("SELECT id FROM Emp WHERE id = 009223372036854775808", whole, "it is unsigned to MySQL"),
        // MySQL does not run LIMIT in the subquery of IN.
        ("SELECT id FROM Emp WHERE dept IN (SELECT id FROM Dept ORDER BY id LIMIT 2)", whole, "LIMIT in the subquery of IN"),
        (
            "SELECT id FROM Emp WHERE dept NOT IN (SELECT id FROM Dept UNION (SELECT id FROM Dept ORDER BY id LIMIT 1))",
            whole,
            "LIMIT in the subquery of IN",
        ),
        // Joins MySQL reads otherwise, or that the dialect does not read.
        ("SELECT e.id FROM Emp e JOIN Dept d", "SELECT e.id FROM Emp e CROSS JOIN Dept d", "JOIN without ON"),
        ("SELECT e.id FROM Emp e FULL JOIN Dept d ON e.dept = d.id", whole, "FULL"),
        ("SELECT id FROM Emp NATURAL JOIN Dept", whole, "NATURAL"),
        ("SELECT e.id FROM Emp e JOIN Dept d USING (id)", whole, "USING"),
        ("SELECT e.id FROM Emp e STRAIGHT_JOIN Dept d ON e.dept = d.id", whole, "STRAIGHT_JOIN"),
        // Clauses.
        ("SELECT id FROM Emp LIMIT 1, 2", "SELECT id FROM Emp LIMIT 2 OFFSET 1", "LIMIT with two numbers"),
        ("SELECT id FROM Emp FOR UPDATE", whole, "locking"),
        ("SELECT SQL_NO_CACHE id FROM Emp", whole, "SELECT"),
        ("SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept WITH ROLLUP", "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept", "ROLLUP"),
        ("WITH RECURSIVE c AS (SELECT id FROM Emp) SELECT id FROM c", whole, "WITH RECURSIVE"),
        ("SELECT id FROM Emp WHERE (id, dept) = (1, 2)", whole, "a row of several values"),
        ("SELECT id FROM Emp WHERE name LIKE 'a!%' ESCAPE '!'", whole, "ESCAPE"),
        ("SELECT id FROM Emp WHERE name REGEXP 'a'", whole, "REGEXP"),
        ("SELECT id FROM Emp WHERE dept IN ()", whole, ""),
    ] {
        match mysql(a, b) {
            Ok(_) => panic!("lowered, and should have been refused: {a}"),
            // Text sqlparser's MySQL grammar does not read is refused as well, one stage earlier.
            Err(FrontendError::Parse(_)) if fragment.is_empty() => {}
            Err(FrontendError::Unsupported(why)) => {
                assert!(why.contains(fragment), "{a}\n  refused for: {why}\n  expected to say: {fragment}")
            }
            Err(e) => panic!("{a}\n  refused as another kind than unsupported: {e}"),
        }
    }
    // What stands beside each of those and is read: an aggregate in HAVING makes the one group, a
    // BIGINT's largest value and a number past 2^64 are the numbers they spell, and a subquery of IN
    // without LIMIT is run.
    for (a, b) in [
        ("SELECT 1 AS one FROM Emp HAVING COUNT(*) > 0", "SELECT 1 AS one FROM Emp HAVING COUNT(id) > 0"),
        ("SELECT id FROM Emp WHERE id IN (9223372036854775807, dept)", whole),
        ("SELECT id FROM Emp WHERE salary IN (18446744073709551616, 1.5)", whole),
        ("SELECT id FROM Emp WHERE dept IN (SELECT id FROM Dept ORDER BY id)", whole),
        ("SELECT id FROM Emp WHERE dept = (SELECT id FROM Dept ORDER BY id LIMIT 1)", whole),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// A `DECIMAL` holds 65 digits, 30 of them after the point. MySQL computes exactly while the result
/// is a number a `DECIMAL` holds and keeps what fits past that, so an operation whose result may be
/// wider is refused: the plan's numbers have no such limit.
#[test]
fn a_decimal_is_computed_on_while_the_result_fits_one() {
    let wide = "CREATE TABLE d (id INT PRIMARY KEY, a DECIMAL(65,0) NOT NULL, b DECIMAL(65,30) NOT NULL);";
    let whole = "SELECT id FROM d";
    for (a, b, fragment) in [
        ("SELECT a + b AS s FROM d", "SELECT b + a AS s FROM d", "`+` over DECIMALs of more digits together"),
        ("SELECT id FROM d WHERE a - b > 0", whole, "`-` over DECIMALs of more digits together"),
        (
            "SELECT a AS c FROM d UNION ALL SELECT b AS c FROM d",
            "SELECT b AS c FROM d UNION ALL SELECT a AS c FROM d",
            "a set operation over DECIMAL columns",
        ),
        ("SELECT COALESCE(a, b) AS c FROM d", "SELECT a AS c FROM d", "COALESCE over DECIMALs of more digits together"),
        ("SELECT CASE WHEN id = 1 THEN a ELSE b END AS c FROM d", "SELECT a AS c FROM d", "a CASE whose results are DECIMALs"),
        ("SELECT SUM(a) AS s FROM d", "SELECT SUM(a) AS s FROM d WHERE TRUE", "SUM over a DECIMAL that leaves it fewer than 22 digits"),
        // Through a derived table and a subquery the columns are the same columns.
        ("SELECT x.p + x.q AS s FROM (SELECT a AS p, b AS q FROM d) x", "SELECT 1.5 AS s FROM d", "`+` over DECIMALs"),
        ("SELECT id FROM d WHERE (SELECT MAX(a) FROM d) + b > 0", whole, "`+` over DECIMALs"),
        ("SELECT id + b AS s FROM d", "SELECT b + id AS s FROM d", "`+` over DECIMALs"),
    ] {
        let (kind, why) = refusal_of(mysql_over(wide, a, b), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(fragment), "{a}\n  refused for: {why}\n  expected to say: {fragment}");
    }
    // Sorting them, taking the least of them and comparing them with a constant loses nothing.
    for (a, b) in [
        ("SELECT id FROM d WHERE a > 5 OR b < 0.5", "SELECT id FROM d WHERE b < 0.5 OR a > 5"),
        ("SELECT MAX(a) AS m, MIN(b) AS n FROM d", "SELECT MAX(a) AS m, MIN(b) AS n FROM d WHERE TRUE"),
        ("SELECT DISTINCT a, b FROM d", "SELECT a, b FROM d GROUP BY a, b"),
        ("SELECT id + 1 AS s FROM d", "SELECT 1 + id AS s FROM d"),
    ] {
        mysql_over(wide, a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }

    // Columns of the widths tables have: sums, differences, and a sum of sums.
    let narrow = "CREATE TABLE d (id INT PRIMARY KEY, p DECIMAL(10,2) NOT NULL, q DECIMAL(15,2), r DECIMAL(12,4));";
    for (a, b) in [
        ("SELECT p + q - r + id + 0.001 AS s FROM d", "SELECT 0.001 + id + p + q - r AS s FROM d"),
        ("SELECT p AS c FROM d UNION SELECT q AS c FROM d", "SELECT q AS c FROM d UNION SELECT p AS c FROM d"),
        (
            "SELECT COALESCE(q, r, p) AS c, SUM(q) AS s FROM d GROUP BY q, r, p",
            "SELECT COALESCE(q, r, p) AS c, SUM(q) AS s FROM d GROUP BY q, r, p",
        ),
        (
            "SELECT SUM(x.s) AS t FROM (SELECT SUM(p) AS s FROM d GROUP BY id) x",
            "SELECT SUM(x.s) + 0 AS t FROM (SELECT SUM(p) AS s FROM d GROUP BY id) x",
        ),
    ] {
        mysql_over(narrow, a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // Forty digits leave room for a sum, and for one digit more.
    let forty = "CREATE TABLE d (id INT PRIMARY KEY, s DECIMAL(40,2) NOT NULL, w DECIMAL(10,2) NOT NULL);";
    mysql_over(forty, "SELECT s + w AS c, SUM(s) AS t FROM d GROUP BY s, w", "SELECT w + s AS c, SUM(s) AS t FROM d GROUP BY s, w")
        .unwrap();
    // A sum of sums of sums has no 22 digits left to grow by.
    let (kind, why) = refusal_of(
        mysql_over(
            narrow,
            "SELECT SUM(y.t) AS u FROM (SELECT SUM(x.s) AS t FROM (SELECT SUM(q) AS s FROM d GROUP BY id) x GROUP BY x.s) y",
            "SELECT 1.5 AS u FROM d",
        ),
        "SUM of SUM of SUM",
    );
    assert_eq!(kind, "unsupported", "{why}");
    assert!(why.contains("fewer than 22 digits"), "{why}");
}

/// Where MySQL joins on a comparison of two numbers, or looks one up among the rows of a subquery, it
/// compares them at one type, of the larger scale of the two, and cuts a value that type does not
/// hold: an `INT` 123456789 joins with a `DECIMAL(10,2)` 99999999.99. Two numbers of one scale are held
/// whole, so a comparison of two numbers is read between two of one known scale, and against a
/// constant.
#[test]
fn two_numbers_are_compared_where_they_are_of_one_scale() {
    let across = "two numbers that are not known to be of one scale";
    let whole = "SELECT id FROM Emp";
    // Emp.salary is a DECIMAL(10,2); id and dept are integers.
    for (a, b) in [
        ("SELECT id FROM Emp WHERE dept = salary", whole),
        ("SELECT id FROM Emp WHERE salary < dept", whole),
        ("SELECT id FROM Emp WHERE salary <= dept", whole),
        ("SELECT id FROM Emp WHERE NOT (salary <> dept)", whole),
        ("SELECT id FROM Emp WHERE salary > dept", whole),
        ("SELECT id FROM Emp WHERE salary >= dept", whole),
        ("SELECT id FROM Emp WHERE salary BETWEEN dept AND 9", whole),
        ("SELECT id FROM Emp WHERE salary IN (dept, 2.5)", whole),
        ("SELECT e.id FROM Emp e JOIN Dept d ON d.id = e.salary", whole),
        ("SELECT e.id FROM Emp e LEFT JOIN Dept d ON d.id = e.salary", whole),
        ("SELECT e.id FROM Emp e, Dept d WHERE d.id = e.salary", whole),
        ("SELECT e.id FROM Emp e WHERE EXISTS (SELECT 1 FROM Dept d WHERE d.id = e.salary)", whole),
        ("SELECT id FROM Emp WHERE salary IN (SELECT id FROM Dept)", whole),
        ("SELECT id FROM Emp WHERE dept NOT IN (SELECT salary FROM Emp)", whole),
        ("SELECT id FROM Emp WHERE 5 IN (SELECT salary FROM Emp)", whole),
        ("SELECT id FROM Emp WHERE salary = (SELECT MAX(id) FROM Dept)", whole),
        ("SELECT dept FROM Emp GROUP BY dept HAVING SUM(salary) > SUM(dept)", "SELECT dept FROM Emp GROUP BY dept"),
        ("SELECT dept FROM Emp GROUP BY dept HAVING SUM(salary) > COUNT(*)", "SELECT dept FROM Emp GROUP BY dept"),
        // The scale of a sum is the larger of its operands' scales, and so is a CASE's.
        ("SELECT id FROM Emp WHERE salary = dept + 0.5", whole),
        ("SELECT id FROM Emp WHERE salary = salary + 0.125", whole),
        ("SELECT id FROM Emp WHERE salary = CASE WHEN id = 1 THEN salary ELSE 0.125 END", whole),
        ("SELECT id FROM Emp WHERE COALESCE(dept, id) = salary", whole),
        // A constant a derived table spells is a column where it is compared.
        ("SELECT e.id FROM Emp e JOIN (SELECT 1.5 AS v FROM Dept) x ON e.salary = x.v", whole),
        ("SELECT e.id FROM Emp e JOIN (SELECT id, 7 AS v FROM Dept) x ON e.salary = x.v", whole),
    ] {
        refused(a, b, across);
    }
    for (a, b) in [
        ("SELECT id FROM Emp WHERE salary = 100", whole),
        ("SELECT id FROM Emp WHERE salary > 1.5 AND dept < 2.5 AND -1 <= salary", whole),
        ("SELECT id FROM Emp WHERE salary = 100000000 OR salary = 99999999.995", whole),
        ("SELECT id FROM Emp WHERE salary IN (1, 2.5) OR salary BETWEEN 1 AND 2.125", whole),
        ("SELECT id FROM Emp WHERE salary = 1 + 2 OR salary < COALESCE(NULL, 5)", whole),
        ("SELECT id FROM Emp WHERE dept = id", whole),
        ("SELECT e.id FROM Emp e JOIN Dept d ON d.id = e.dept", whole),
        ("SELECT e.id FROM Emp e JOIN Emp f ON e.salary = f.salary AND e.id < f.id", whole),
        ("SELECT id FROM Emp WHERE salary IN (SELECT salary FROM Emp WHERE dept = 1)", whole),
        ("SELECT id FROM Emp WHERE dept IN (SELECT id FROM Dept)", whole),
        ("SELECT id FROM Emp WHERE id IN (SELECT COUNT(*) FROM Emp GROUP BY dept)", whole),
        ("SELECT id FROM Emp WHERE salary > (SELECT MAX(salary) FROM Emp)", whole),
        ("SELECT e.id FROM Emp e WHERE EXISTS (SELECT 1 FROM Emp f WHERE f.salary > e.salary)", whole),
        ("SELECT dept FROM Emp GROUP BY dept HAVING SUM(salary) > 1000", "SELECT dept FROM Emp GROUP BY dept"),
        ("SELECT dept FROM Emp GROUP BY dept HAVING SUM(salary) > MAX(salary)", "SELECT dept FROM Emp GROUP BY dept"),
        ("SELECT dept FROM Emp GROUP BY dept HAVING SUM(dept) > COUNT(*)", "SELECT dept FROM Emp GROUP BY dept"),
        // One scale through a sum, a CASE and a derived table.
        ("SELECT id FROM Emp WHERE salary = salary + 0.25", whole),
        ("SELECT id FROM Emp WHERE salary + dept > salary", whole),
        ("SELECT id FROM Emp WHERE salary = CASE WHEN id = 1 THEN salary ELSE NULL END", whole),
        ("SELECT e.id FROM Emp e JOIN (SELECT 1.50 AS v FROM Dept) x ON e.salary = x.v", whole),
        ("SELECT e.id FROM Emp e JOIN (SELECT dept, SUM(salary) AS s FROM Emp GROUP BY dept) x ON e.salary = x.s", whole),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }

    // The check does not tell the decimal columns of a pair apart: where two scales are declared, no
    // comparison of two decimals is read, and a comparison of two integers is.
    let two = "CREATE TABLE d (id INT PRIMARY KEY, p DECIMAL(10,2) NOT NULL, r DECIMAL(12,4));
               CREATE TABLE n (id INT PRIMARY KEY, k INT NOT NULL);";
    for a in [
        "SELECT x.id FROM d x JOIN d y ON x.p = y.r",
        "SELECT x.id FROM d x JOIN d y ON x.p = y.p AND x.id < y.id",
        "SELECT id FROM d WHERE p IN (SELECT p FROM d)",
    ] {
        let (kind, why) = refusal_of(mysql_over(two, a, "SELECT id FROM d"), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(across), "{a}\n  refused for: {why}");
    }
    for a in ["SELECT x.id FROM d x JOIN n y ON x.id = y.k", "SELECT id FROM d WHERE p > 1.5 AND r = 2"] {
        mysql_over(two, a, "SELECT id FROM d").unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // One scale at any widths, the scale 0 of an integer among them.
    let twos = "CREATE TABLE d (id INT PRIMARY KEY, p DECIMAL(10,2) NOT NULL, q DECIMAL(40,2));";
    let wholes = "CREATE TABLE d (id BIGINT PRIMARY KEY, k DECIMAL(5,0) NOT NULL, w DECIMAL(65,0));";
    for (ddl, a) in [
        (twos, "SELECT x.id FROM d x JOIN d y ON x.p = y.q"),
        (twos, "SELECT id FROM d WHERE q IN (SELECT p FROM d)"),
        (wholes, "SELECT x.id FROM d x JOIN d y ON x.k = y.w AND x.id = y.k"),
        (wholes, "SELECT id FROM d WHERE w IN (SELECT id FROM d)"),
    ] {
        mysql_over(ddl, a, "SELECT id FROM d").unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// In a `DATE` or `DATETIME` column declared `NOT NULL`, MySQL's `IS NULL` finds the zero date, which
/// `INSERT IGNORE` stores there. The plan's column has no such row, so the test is refused wherever a
/// date of such a column may reach it.
#[test]
fn a_null_test_on_a_date_is_read_where_no_date_column_is_not_null() {
    let ddl = "CREATE TABLE s (id INT PRIMARY KEY, d DATE NOT NULL, n DATE, t DATETIME NOT NULL);
               CREATE TABLE f (id INT PRIMARY KEY, n DATE, t DATETIME, v VARCHAR(9) NOT NULL);";
    let whole = "SELECT id FROM s";
    for (a, b) in [
        ("SELECT id FROM s WHERE d IS NULL", "SELECT id FROM s WHERE FALSE"),
        ("SELECT id FROM s WHERE NOT (d IS NOT NULL)", "SELECT id FROM s WHERE FALSE"),
        ("SELECT id FROM s WHERE t IS NOT NULL", whole),
        // The check does not tell the columns of a table apart: n is a date beside two such columns.
        ("SELECT id FROM s WHERE n IS NULL", "SELECT id FROM s WHERE NOT (n IS NOT NULL)"),
        // Nor after a join, a derived table, an aggregate or a CASE.
        ("SELECT f.id FROM f LEFT JOIN s ON s.id = f.id WHERE s.d IS NULL", "SELECT id FROM f WHERE id NOT IN (SELECT id FROM s)"),
        ("SELECT x.id FROM (SELECT id, d AS e FROM s) x WHERE x.e IS NULL", "SELECT id FROM s WHERE FALSE"),
        ("SELECT id FROM s WHERE (SELECT MAX(d) FROM s) IS NULL", "SELECT id FROM s WHERE FALSE"),
        ("SELECT id FROM s WHERE CASE WHEN id = 1 THEN n ELSE d END IS NULL", "SELECT id FROM s WHERE FALSE"),
        ("SELECT f.id FROM f WHERE EXISTS (SELECT 1 FROM s WHERE s.d IS NULL AND s.id = f.id)", "SELECT id FROM f WHERE FALSE"),
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, b), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("MySQL finds the zero date 0000-00-00 with IS NULL"), "{a}\n  refused for: {why}");
    }
    for (a, b) in [
        // A table whose dates may all be NULL, and a test on what is not a date.
        ("SELECT id FROM f WHERE n IS NULL OR t IS NOT NULL", "SELECT id FROM f WHERE t IS NOT NULL OR n IS NULL"),
        ("SELECT id FROM s WHERE id IS NULL", "SELECT id FROM s WHERE FALSE AND d = n"),
        (
            "SELECT f.id FROM f LEFT JOIN s ON s.id = f.id WHERE s.id IS NULL",
            "SELECT f.id FROM f LEFT JOIN s ON s.id = f.id WHERE s.id IS NULL",
        ),
        // A date of f where s is only named further in.
        (
            "SELECT id FROM f WHERE n IS NULL AND EXISTS (SELECT 1 FROM s WHERE s.id = f.id)",
            "SELECT id FROM f WHERE n IS NULL AND id IN (SELECT id FROM s)",
        ),
    ] {
        mysql_over(ddl, a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// The text is cut into tokens by a list of what MySQL and the parser are known to cut alike. What is
/// not on it stops there: MySQL gives each of these a meaning the parser does not, or none.
#[test]
fn a_token_mysql_reads_otherwise_is_refused() {
    let whole = "SELECT id FROM Emp";
    for (a, fragment) in [
        // MySQL runs the text of `/*! */` as SQL, and reads `/*+ */` as a hint.
        ("SELECT id FROM Emp /*! WHERE id = 1 */", "`/*!`"),
        ("SELECT /*+ NO_INDEX(Emp) */ id FROM Emp", "`/*+`"),
        ("SELECT id FROM Emp /* a /* b */ WHERE id = 1", "a comment inside a comment"),
        // A backslash is an escape in a MySQL string, and a character in a PostgreSQL one.
        (r"SELECT id FROM Emp WHERE name = 'a\'b'", "a backslash in a string"),
        (r"SELECT id FROM Emp WHERE name LIKE 'a\_b'", "a backslash in a string"),
        // Numbers: an exponent is a double, hexadecimal a string of bytes.
        ("SELECT id FROM Emp WHERE id = 1e2", "the number 1e2"),
        // A literal longer than a DECIMAL is a double somewhere past it, and equal to its neighbours.
        (
            "SELECT id FROM Emp WHERE id = 123456789012345678901234567890123456789012345678901234567890123456",
            "more digits than a DECIMAL of MySQL holds",
        ),
        ("SELECT id FROM Emp WHERE id = 0.0000000000000000000000000000001", "more digits than a DECIMAL of MySQL holds"),
        ("SELECT id FROM Emp WHERE id = 0x1F", "not a token the MySQL dialect reads"),
        ("SELECT id FROM Emp WHERE name = X'41'", "not a token the MySQL dialect reads"),
        ("SELECT id FROM Emp WHERE name = N'a'", "not a token the MySQL dialect reads"),
        // A string after a name is an alias to MySQL; two strings in a row are one string; a name
        // before a string may be a character set.
        ("SELECT id 'n' FROM Emp", "the string 'n' after id"),
        ("SELECT id FROM Emp WHERE name = 'a' 'b'", "the string 'b' after 'a'"),
        ("SELECT id FROM Emp WHERE name = _utf8mb4'a'", "the string 'a' after _utf8mb4"),
        // `COUNT (` is a name and not a call: IGNORE_SPACE is off.
        ("SELECT COUNT (*) AS n FROM Emp", "COUNT followed by a blank and `(`"),
        // `--` is a comment only before a blank, and a blank to MySQL is an ASCII one: before a
        // no-break space, or an ideographic one, the parser reads a comment and MySQL a name.
        ("SELECT id FROM Emp WHERE id = 1--1", "`--`"),
        ("SELECT id --\u{a0}x\nFROM Emp", "a blank to the parser and not to MySQL"),
        ("SELECT id --\u{3000}+ 1\nFROM Emp", "a blank to the parser and not to MySQL"),
        ("SELECT id --\u{85}+ 1\nFROM Emp", "a blank to the parser and not to MySQL"),
        // A NUL ends a comment to MySQL, and the statement: what follows on the next line is not read.
        ("SELECT id FROM Emp -- x\0\nWHERE id = 1", "a NUL character"),
        ("SELECT id FROM Emp WHERE name = 'a\0'", "a NUL character"),
        // Parameters and user variables.
        ("SELECT id FROM Emp WHERE id = ?", "a parameter or a user variable"),
        ("SELECT id FROM Emp WHERE id = @x", "the name @x"),
        ("SELECT @x := id FROM Emp", "the name @x"),
        // Names: a reserved word outside backticks, and anything but ASCII letters, digits and `_`.
        ("SELECT rank FROM Emp", "rank as a name: it is a reserved word of MySQL 8.4"),
        ("SELECT id AS `a b` FROM Emp", "the name `a b`"),
        ("SELECT id AS `1a` FROM Emp", "the name `1a`"),
        ("SELECT id AS é FROM Emp", "the name é"),
        // A name of MySQL is 64 characters at most.
        (
            "SELECT id AS a2345678901234567890123456789012345678901234567890123456789012345 FROM Emp",
            "longer than the 64 characters",
        ),
    ] {
        refused(a, whole, fragment);
    }
    mysql("SELECT id AS a234567890123456789012345678901234567890123456789012345678901234 FROM Emp", whole).unwrap();
    // In backticks a reserved word is a name, and a comment is a comment.
    let ddl = "CREATE TABLE t (`rank` INT, `Key` INT);";
    mysql_over(ddl, "SELECT `rank`, `key` FROM t -- all of it\n", "SELECT `RANK`, `KEY` FROM t # the same\n /* twice */")
        .unwrap();
    // `--` before a tab, and before the end of its line, is a comment to both.
    mysql_over(ddl, "SELECT `rank`, `key` --\tthe two\n--\nFROM t", "SELECT `RANK`, `KEY` FROM t --\r\n").unwrap();
    // A number of 65 digits, or of 30 after the point, is the number it spells.
    for n in ["12345678901234567890123456789012345678901234567890123456789012345", "0.000000000000000000000000000001"] {
        mysql(&format!("SELECT id FROM Emp WHERE id = {n}"), whole).unwrap();
    }
}

/// `CREATE TABLE`: a few column types, each read as the PostgreSQL type that holds the same values,
/// and the keys MySQL enforces. A clause that is not read is not dropped: the table is refused.
#[test]
fn a_table_is_read_from_a_few_types_and_its_keys() {
    let q = ("SELECT * FROM t", "SELECT * FROM t WHERE TRUE");
    let lowered =
        |ddl: &str| mysql_over(&format!("{ddl};"), q.0, q.1).unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"));
    let plan = lowered(
        "CREATE TABLE t (a TINYINT, b SMALLINT, c MEDIUMINT, d INTEGER, e BIGINT, f VARCHAR(10), g TEXT, h DATE, \
         i DATETIME, j DATETIME(3), k DECIMAL, l DECIMAL(5), m NUMERIC(12,4), n INT NOT NULL DEFAULT 0 COMMENT 'x')",
    );
    let types: Vec<&str> = plan["schemas"][0]["types"].as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
    assert_eq!(
        types,
        ["INTEGER", "INTEGER", "INTEGER", "INTEGER", "INTEGER", "VARCHAR", "VARCHAR", "DATE", "TIMESTAMP", "TIMESTAMP",
         "REAL", "REAL", "REAL", "INTEGER"]
    );
    // A primary key is NOT NULL and a key; UNIQUE is a key where its columns are NOT NULL, and no
    // key where one may be NULL (MySQL keeps any number of rows with a NULL there); an index and a
    // foreign key say nothing the plan states.
    let plan = lowered(
        "CREATE TABLE u (id INT PRIMARY KEY);
         CREATE TABLE t (a INT, b INT, c INT NOT NULL UNIQUE, d INT UNIQUE, PRIMARY KEY (a, b), \
         UNIQUE KEY uk (b, c), UNIQUE KEY un (c, d), KEY ix (c), CONSTRAINT fk FOREIGN KEY (c) REFERENCES u (id))",
    );
    let t = &plan["schemas"][1];
    assert_eq!(t["nullable"], serde_json::json!([false, false, false, true]));
    let mut keys: Vec<Vec<u64>> = t["key"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_array().unwrap().iter().map(|c| c.as_u64().unwrap()).collect())
        .collect();
    keys.sort();
    assert_eq!(keys, [vec![0, 1], vec![1, 2], vec![2]]);

    for (ddl, fragment) in [
        ("CREATE TABLE t (a INT UNSIGNED)", "the column type"),
        ("CREATE TABLE t (a CHAR(3))", "the column type"),
        ("CREATE TABLE t (a VARCHAR(3) CHARACTER SET latin1)", "the column option"),
        // `CREATE TABLE … SELECT` fills the table from a query.
        ("CREATE TABLE t (a INT) SELECT 1 AS a", "states something more"),
        ("CREATE TABLE t (a VARCHAR(3) COLLATE utf8mb4_general_ci)", "the column option"),
        ("CREATE TABLE t (a ENUM('x', 'y'))", "the column type"),
        ("CREATE TABLE t (a FLOAT)", "the column type"),
        ("CREATE TABLE t (a DOUBLE)", "the column type"),
        ("CREATE TABLE t (a BOOLEAN)", "the column type"),
        ("CREATE TABLE t (a TIMESTAMP)", "the column type"),
        ("CREATE TABLE t (a TIME)", "the column type"),
        ("CREATE TABLE t (a DECIMAL(70,2))", "not a DECIMAL of MySQL"),
        ("CREATE TABLE t (a INT AUTO_INCREMENT PRIMARY KEY)", "the column option"),
        ("CREATE TABLE t (a INT, b INT GENERATED ALWAYS AS (a + 1))", "the column option"),
        ("CREATE TABLE t (a INT, A INT)", "two columns named a"),
        ("CREATE TABLE t (a INT PRIMARY KEY, b INT, PRIMARY KEY (b))", "two primary keys"),
        ("CREATE TABLE t (a VARCHAR(10), UNIQUE (a(3)))", "not a column by its name"),
        ("CREATE TABLE t (a INT) ENGINE=MyISAM", "states something more"),
        ("CREATE TABLE t (a INT) DEFAULT CHARSET=latin1", "states something more"),
        ("CREATE TABLE IF NOT EXISTS t (a INT)", "states something more"),
        ("CREATE TEMPORARY TABLE t (a INT)", "states something more"),
        ("CREATE TABLE db.t (a INT)", "a table named with its database"),
        ("CREATE TABLE t (a INT); CREATE TABLE t (a INT)", "created twice"),
    ] {
        match mysql_over(&format!("{ddl};"), q.0, q.1) {
            Ok(_) => panic!("lowered, and should have been refused: {ddl}"),
            Err(FrontendError::Parse(_)) if fragment.is_empty() => {}
            Err(FrontendError::Unsupported(why)) => {
                assert!(why.contains(fragment), "{ddl}\n  refused for: {why}\n  expected to say: {fragment}")
            }
            Err(e) => panic!("{ddl}\n  refused as another kind than unsupported: {e}"),
        }
    }
}

/// Only `CREATE TABLE` and two `SELECT`s: no DML, no other statement, and no catalog but the one the
/// pair declares.
#[test]
fn a_pair_is_tables_and_two_selects_over_the_declared_catalog() {
    refused("DELETE FROM Emp", "DELETE FROM Emp WHERE TRUE", "DELETE");
    refused("UPDATE Emp SET dept = 1", "UPDATE Emp SET dept = 1 WHERE TRUE", "UPDATE");
    refused("SET @x = 1", "SELECT id FROM Emp", "");
    let src = format!("{MY_DDL}\nSELECT id FROM Emp;\nSELECT id FROM Emp WHERE TRUE;\n");
    for source in [CatalogSource::Inferred, CatalogSource::InferredSeeded] {
        let (kind, why) = refusal_of(lower_with_dialect(&src, source, Dialect::MySql), &src);
        assert_eq!(kind, "unsupported", "{why}");
        assert!(why.contains("type inference in the MySQL dialect"), "{why}");
    }
}

#[test]
fn reserved_words_are_in_order_and_of_one_case() {
    let words = sqleq::mysql::RESERVED;
    assert!(words.windows(2).all(|w| w[0] < w[1]), "sorted, each once: the lookup is a binary search");
    let upper = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    assert!(words.iter().all(|w| w.as_bytes().first().is_some_and(u8::is_ascii_uppercase) && w.bytes().all(upper)));
    for word in ["SELECT", "RANK", "KEY", "GROUPS", "LATERAL", "ROW_NUMBER"] {
        assert!(words.contains(&word), "{word}");
    }
    // Words MySQL does not reserve, though other dialects do.
    for word in ["NAME", "DATE", "TYPE", "USER", "STATUS", "COUNT", "OFFSET"] {
        assert!(!words.contains(&word), "{word}");
    }
}
