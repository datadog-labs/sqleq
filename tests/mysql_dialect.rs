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
    refused("SELECT ABS(id) AS h FROM Emp", "SELECT id AS h FROM Emp", "the function ABS");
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
        // Statements MySQL does not take, which the parser reads as something.
        ("SELECT id, * FROM Emp", "SELECT id, Emp.* FROM Emp", "`*` after another select item"),
        ("SELECT e.id FROM Emp e, Emp e", whole, "two tables named e in one FROM"),
        ("SELECT COUNT(*) AS n FROM Emp JOIN Emp ON 1 = 1", "SELECT COUNT(*) AS n FROM Emp", "two tables named Emp"),
        // A table and a derived table of one name it takes, and reads a column off one of them.
        ("SELECT e.id FROM Emp e JOIN (SELECT id FROM Dept) e ON 1 = 1", whole, "two tables named e in one FROM"),
        (
            "WITH c AS (SELECT id FROM Emp), c AS (SELECT id FROM Dept) SELECT id FROM c",
            whole,
            "two WITH queries named c",
        ),
        // A quotient MySQL compares with more digits than it shows
        // ([`a_division_is_a_function_of_its_own`]).
        ("SELECT id FROM Emp WHERE id / 2 = 1", whole, "a quotient of `/` or `AVG` read"),
        // `||` is OR, `&&` is AND, `!` binds tighter than NOT.
        ("SELECT name || 'x' AS n FROM Emp", "SELECT name AS n FROM Emp", "`||`"),
        ("SELECT id FROM Emp WHERE id = 1 && dept = 1", whole, "`&&`"),
        ("SELECT id FROM Emp WHERE ! (id = 1)", whole, "`!`"),
        ("SELECT id FROM Emp WHERE id = 1 XOR dept = 1", whole, "XOR"),
        // A string against a number is compared as numbers, and a number against a string.
        ("SELECT id FROM Emp WHERE name = 1", whole, "a conversion from INTEGER to VARCHAR"),
        ("SELECT id FROM Emp WHERE id = '1'", whole, "a conversion from INTEGER to VARCHAR"),
        ("SELECT id FROM Emp WHERE id IN ('1', '2')", whole, "a conversion"),
        // A string against a date is compared as dates where MySQL can read one, by rules of its own
        // past a date written out ([`a_date_is_what_mysql_makes_of_it`]), and a `COALESCE` of the
        // two is a string.
        ("SELECT id FROM Emp WHERE hired = '2020-1-31'", whole, "a conversion from VARCHAR to DATE"),
        ("SELECT id FROM Emp WHERE hired = '20200131'", whole, "a conversion from VARCHAR to DATE"),
        ("SELECT id FROM Emp WHERE hired = '2020-02-30'", whole, "a conversion from VARCHAR to DATE"),
        ("SELECT id FROM Emp WHERE hired < '2020-01-31 10:00:00'", whole, "a conversion from VARCHAR to DATE"),
        ("SELECT id FROM Emp WHERE seen < '2020-01-31 10:00:00.5'", whole, "a conversion from VARCHAR to TIMESTAMP"),
        ("SELECT id FROM Emp WHERE seen < '2020-01-31 10:00'", whole, "a conversion from VARCHAR to TIMESTAMP"),
        ("SELECT id FROM Emp WHERE name = hired", whole, "a conversion from VARCHAR to DATE"),
        ("SELECT COALESCE(hired, '2020-01-31') AS h FROM Emp", "SELECT hired AS h FROM Emp", "values of two kinds"),
        ("SELECT id FROM Emp WHERE hired = seen", whole, "MySQL"),
        ("SELECT id FROM Emp WHERE hired = DATE '2020-02-30'", whole, "of a day there is"),
        ("SELECT id FROM Emp WHERE hired = DATE '20200131'", whole, "DATE 'YYYY-MM-DD'"),
        ("SELECT id FROM Emp WHERE seen = TIMESTAMP '2020-01-31'", whole, "TIMESTAMP 'YYYY-MM-DD HH:MM:SS'"),
        // A number is a condition, true where it is not 0 ([`a_condition_is_the_integer_mysql_makes_of_it`]);
        // a string or a date MySQL converts to a number first.
        ("SELECT id FROM Emp WHERE name", whole, "a conversion from INTEGER to VARCHAR"),
        ("SELECT id FROM Emp WHERE hired", whole, "a conversion from INTEGER to DATE"),
        ("SELECT id FROM Emp WHERE NOT seen", whole, "a conversion from INTEGER to TIMESTAMP"),
        ("SELECT IF(name, 'a', 'b') AS n FROM Emp", "SELECT name AS n FROM Emp", "a conversion from INTEGER to VARCHAR"),
        ("SELECT id FROM Emp WHERE (dept = 1) = 'x'", whole, "a conversion from INTEGER to VARCHAR"),
        // A condition is the integer 1 or 0, and compared as an integer is.
        ("SELECT (salary > 10) = salary AS x FROM Emp", "SELECT 1 AS x FROM Emp", "of one scale"),
        // A condition that is an operand of another operator is read in parentheses only: the two
        // grammars are not relied on to group a chain alike.
        ("SELECT id FROM Emp WHERE dept = 1 = 1", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept = 1 IS NULL", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept < id BETWEEN 0 AND 1", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept = id IN (0, 1)", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept = 1 LIKE 1", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept <=> id = 1", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept = id <=> 1", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept = NOT id", whole, "write it in parentheses"),
        ("SELECT id FROM Emp WHERE dept IS TRUE = 1", whole, "write it in parentheses"),
        // The parser folds `NOT` into the EXISTS before it reads `IS NULL`; MySQL's `NOT` takes both.
        ("SELECT id FROM Emp WHERE NOT EXISTS (SELECT 1 FROM Dept) IS NULL", whole, "write it in parentheses"),
        ("SELECT id, NOT EXISTS (SELECT 1 FROM Dept) + 1 AS v FROM Emp", whole, "write it in parentheses"),
        // `TRUE` is a constant as a key, and 1 is a position.
        ("SELECT COUNT(*) AS n FROM Emp GROUP BY TRUE", "SELECT COUNT(*) AS n FROM Emp", "as a key of GROUP BY"),
        ("SELECT id FROM Emp ORDER BY (FALSE), id LIMIT 1", "SELECT id FROM Emp ORDER BY id LIMIT 1", "as a key of ORDER BY"),
        // A product of decimals is rounded past thirty digits after the point; `AVG` of a decimal
        // is shown to a scale the check does not follow.
        ("SELECT salary * 2 AS d FROM Emp", "SELECT 2 * salary AS d FROM Emp", "`*` over anything but two integers"),
        (
            "SELECT AVG(salary) AS a FROM Emp",
            "SELECT AVG(salary) AS a FROM Emp WHERE TRUE",
            "`/` or `AVG` of a DECIMAL not known to be of scale 0",
        ),
        // The columns of a set operation, the results of a CASE, the arguments of COALESCE: MySQL
        // converts across kinds by its own rules.
        ("SELECT CASE WHEN id = 1 THEN name ELSE dept END AS c FROM Emp", "SELECT name AS c FROM Emp", "MySQL"),
        ("SELECT COALESCE(name, dept) AS c FROM Emp", "SELECT name AS c FROM Emp", "MySQL"),
        // MySQL's own functions, and PostgreSQL's under the same name, are not read.
        ("SELECT LENGTH(name) AS n FROM Emp", "SELECT 1 AS n FROM Emp", "the function LENGTH"),
        ("SELECT ABS(salary) AS n FROM Emp", "SELECT salary AS n FROM Emp", "the function ABS"),
        ("SELECT CAST(id AS CHAR) AS n FROM Emp", "SELECT name AS n FROM Emp", "CAST"),
        ("SELECT id FROM Emp WHERE hired > DATE '2020-01-01' - INTERVAL 1 MONTH", whole, "INTERVAL n DAY"),
        ("SELECT YEAR(hired) AS y FROM Emp", "SELECT 1 AS y FROM Emp", "the function YEAR"),
        // Windows stay refused in both dialects.
        ("SELECT ROW_NUMBER() OVER (ORDER BY id) AS r FROM Emp", "SELECT id AS r FROM Emp", "ROW_NUMBER"),
        ("SELECT SUM(id) OVER () AS r FROM Emp", "SELECT id AS r FROM Emp", "window function SUM"),
        // An alias where MySQL may read it and PostgreSQL a column, or the other way round.
        (
            "SELECT dept, SUM(salary) AS s FROM Emp GROUP BY dept HAVING SUM(s) > 10",
            "SELECT dept, SUM(salary) AS s FROM Emp GROUP BY dept HAVING SUM(salary) > 10",
            "the select alias s named in HAVING inside an aggregate or a subquery",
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
        // MySQL 8.4 drops the DISTINCT or the GROUP BY of a subquery of EXISTS and keeps its OFFSET:
        // over three rows of one `dept`, the first of these finds a second distinct row.
        (
            "SELECT id FROM Emp WHERE EXISTS (SELECT DISTINCT dept FROM Emp LIMIT 1 OFFSET 1)",
            whole,
            "OFFSET in the subquery of EXISTS",
        ),
        (
            "SELECT id FROM Emp e WHERE NOT EXISTS (SELECT d.id FROM Dept d WHERE d.id = e.dept GROUP BY d.id LIMIT 1 OFFSET 1)",
            whole,
            "OFFSET in the subquery of EXISTS",
        ),
        (
            "SELECT id FROM Emp WHERE EXISTS (SELECT id FROM Dept UNION (SELECT id FROM Dept ORDER BY id LIMIT 5 OFFSET 2))",
            whole,
            "OFFSET in the subquery of EXISTS",
        ),
        // `LIMIT a, b` skips `a` rows.
        (
            "SELECT id FROM Emp WHERE EXISTS (SELECT DISTINCT dept FROM Emp LIMIT 1, 1)",
            whole,
            "OFFSET in the subquery of EXISTS",
        ),
        ("SELECT id FROM Emp ORDER BY id LIMIT 18446744073709551616, 1", whole, "below 2^64"),
        // A count of 2^64 or more is a syntax error to MySQL.
        ("SELECT id FROM Emp ORDER BY id LIMIT 18446744073709551616", whole, "below 2^64"),
        ("SELECT id FROM Emp ORDER BY id LIMIT 1 OFFSET 99999999999999999999", whole, "below 2^64"),
        // Joins MySQL reads otherwise, or that the dialect does not read.
        ("SELECT e.id FROM Emp e LEFT JOIN Dept d JOIN Dept f ON f.id = e.dept", whole, ""),
        ("SELECT e.id FROM Emp e FULL JOIN Dept d ON e.dept = d.id", whole, "FULL"),
        ("SELECT id FROM Emp NATURAL JOIN Dept", whole, "NATURAL"),
        ("SELECT e.id FROM Emp e JOIN Dept d USING (id)", whole, "USING"),
        ("SELECT e.id FROM Emp e STRAIGHT_JOIN Dept d ON e.dept = d.id", whole, "STRAIGHT_JOIN"),
        // Clauses.
        ("SELECT id FROM Emp LIMIT 1, dept", whole, "LIMIT or OFFSET of anything but a whole number"),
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
    // BIGINT's largest value and a number past 2^64 are the numbers they spell, a subquery of IN
    // without LIMIT is run, a subquery of EXISTS that skips no row of its own is asked for a row,
    // and a BIGINT's largest value is a count.
    for (a, b) in [
        ("SELECT 1 AS one FROM Emp HAVING COUNT(*) > 0", "SELECT 1 AS one FROM Emp HAVING COUNT(id) > 0"),
        ("SELECT id FROM Emp WHERE id + 0 IN (9223372036854775807, dept)", whole),
        ("SELECT id FROM Emp WHERE salary + 0 IN (18446744073709551616, 1.5)", whole),
        ("SELECT id FROM Emp WHERE dept IN (SELECT id FROM Dept ORDER BY id)", whole),
        ("SELECT id FROM Emp WHERE dept = (SELECT id FROM Dept ORDER BY id LIMIT 1)", whole),
        ("SELECT id FROM Emp WHERE EXISTS (SELECT DISTINCT dept FROM Emp ORDER BY dept LIMIT 1)", whole),
        ("SELECT id FROM Emp WHERE EXISTS (SELECT DISTINCT dept FROM Emp ORDER BY dept LIMIT 1 OFFSET 0)", whole),
        ("SELECT id FROM Emp WHERE EXISTS (SELECT DISTINCT dept FROM Emp ORDER BY dept LIMIT 0, 1)", whole),
        (
            "SELECT id FROM Emp WHERE EXISTS (SELECT 1 FROM (SELECT DISTINCT dept FROM Emp ORDER BY dept LIMIT 1 OFFSET 1) z)",
            whole,
        ),
        ("SELECT id FROM Emp WHERE dept = (SELECT DISTINCT id FROM Dept ORDER BY id LIMIT 1 OFFSET 1)", whole),
        ("SELECT id FROM Emp ORDER BY id LIMIT 9223372036854775807", whole),
        ("SELECT id FROM Emp ORDER BY id LIMIT 000000000000000000000002 OFFSET 9223372036854775807", whole),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// What only MySQL spells, and both dialects mean: as (MySQL's spelling, PostgreSQL's spelling) of
/// each side, like [`SHARED`].
const SPELLED: &[[(&str, &str); 2]] = &[
    [
        ("SELECT IFNULL(name, 'none') AS n FROM Emp", r#"SELECT COALESCE("name", 'none') AS "n" FROM "Emp""#),
        (
            "SELECT IF(dept = 1, 'a', 'b') AS n FROM Emp",
            r#"SELECT CASE WHEN "dept" = 1 THEN 'a' ELSE 'b' END AS "n" FROM "Emp""#,
        ),
    ],
    [
        ("SELECT id FROM Emp WHERE ISNULL(name)", r#"SELECT "id" FROM "Emp" WHERE "name" IS NULL"#),
        (
            "SELECT id FROM Emp WHERE NOT ISNULL(name) AND ISNULL (dept)",
            r#"SELECT "id" FROM "Emp" WHERE NOT ("name" IS NULL) AND ("dept" IS NULL)"#,
        ),
    ],
    [
        (
            "SELECT e.id FROM Emp e JOIN Dept d ON e.dept <=> d.id",
            r#"SELECT "e"."id" FROM "Emp" "e" JOIN "Dept" "d" ON "e"."dept" IS NOT DISTINCT FROM "d"."id""#,
        ),
        (
            "SELECT id FROM Emp WHERE NOT dept <=> 1 OR name <=> 'bob'",
            r#"SELECT "id" FROM "Emp" WHERE NOT ("dept" IS NOT DISTINCT FROM 1) OR ("name" IS NOT DISTINCT FROM 'bob')"#,
        ),
    ],
    [
        (
            "SELECT id FROM Emp ORDER BY id LIMIT 2, 5",
            r#"SELECT "id" FROM "Emp" ORDER BY "id" NULLS FIRST LIMIT 5 OFFSET 2"#,
        ),
        (
            "SELECT id FROM Emp ORDER BY id LIMIT 5 OFFSET 2",
            r#"SELECT "id" FROM "Emp" ORDER BY "id" NULLS FIRST LIMIT 5 OFFSET 2"#,
        ),
    ],
    [
        ("SELECT e.id FROM Emp e JOIN Dept d", r#"SELECT "e"."id" FROM "Emp" "e" CROSS JOIN "Dept" "d""#),
        (
            "SELECT e.id FROM Emp e JOIN Dept f ON f.id = e.dept INNER JOIN Dept d",
            r#"SELECT "e"."id" FROM "Emp" "e" JOIN "Dept" "f" ON "f"."id" = "e"."dept" CROSS JOIN "Dept" "d""#,
        ),
    ],
    [
        (
            "SELECT e.id FROM Emp e CROSS JOIN Dept d ON e.dept = d.id",
            r#"SELECT "e"."id" FROM "Emp" "e" INNER JOIN "Dept" "d" ON "e"."dept" = "d"."id""#,
        ),
        (
            "SELECT e.id FROM Emp e JOIN Dept d WHERE e.dept = d.id",
            r#"SELECT "e"."id" FROM "Emp" "e" CROSS JOIN "Dept" "d" WHERE "e"."dept" = "d"."id""#,
        ),
    ],
    [
        (
            "SELECT CONCAT(name, '-', name) AS n FROM Emp",
            r#"SELECT ("name" || '-' || "name") AS "n" FROM "Emp""#,
        ),
        (
            "SELECT id FROM Emp WHERE CONCAT (name, 'x') = CONCAT('y', name)",
            r#"SELECT "id" FROM "Emp" WHERE ("name" || 'x') = ('y' || "name")"#,
        ),
    ],
];

/// `IFNULL`, `IF`, `ISNULL`, `<=>`, `LIMIT a, b`, `JOIN` without `ON` and `CONCAT` over strings
/// are spellings of what both dialects have: each lowers to the plan PostgreSQL makes of its own
/// spelling. What MySQL does with one of them that the other spelling does not say is refused.
#[test]
fn a_spelling_only_mysql_has_lowers_to_the_plan_of_the_one_both_have() {
    for [(my_a, pg_a), (my_b, pg_b)] in SPELLED {
        let my = mysql(my_a, my_b).unwrap_or_else(|e| panic!("{my_a}\n{my_b}\n  refused: {e}"));
        let pg = postgres(pg_a, pg_b).unwrap_or_else(|e| panic!("{pg_a}\n{pg_b}\n  refused: {e}"));
        assert_eq!(queries(&my), queries(&pg), "{my_a}\n{my_b}");
    }
    let whole = "SELECT id FROM Emp";
    for (a, b, fragment) in [
        // `CONCAT` writes a number or a date out by MySQL's rules, and of one value it is the value
        // as a string, under the call's name.
        ("SELECT CONCAT(name, id) AS n FROM Emp", "SELECT name AS n FROM Emp", "a conversion from INTEGER to VARCHAR"),
        ("SELECT CONCAT(name, hired) AS n FROM Emp", "SELECT name AS n FROM Emp", "a conversion from DATE to VARCHAR"),
        ("SELECT CONCAT(name) AS n FROM Emp", "SELECT name AS n FROM Emp", "CONCAT over 1 argument"),
        ("SELECT CONCAT(DISTINCT name, 'x') AS n FROM Emp", "SELECT name AS n FROM Emp", "CONCAT over 2 argument(s) with DISTINCT"),
        // The arguments of `IFNULL` and the results of `IF` are of one kind, as a `COALESCE`'s and a
        // `CASE`'s are, and the first argument of `IF` is a condition.
        ("SELECT IFNULL(name, 0) AS n FROM Emp", "SELECT name AS n FROM Emp", "which MySQL"),
        ("SELECT IFNULL(name) AS n FROM Emp", "SELECT name AS n FROM Emp", "IFNULL over 1 argument"),
        ("SELECT IF(dept = 1, name, dept) AS n FROM Emp", "SELECT name AS n FROM Emp", "which MySQL"),
        ("SELECT IF(dept = 1, 'a') AS n FROM Emp", "SELECT name AS n FROM Emp", "IF over 2 argument"),
        ("SELECT `IF`(dept = 1, 'a', 'b') AS n FROM Emp", "SELECT name AS n FROM Emp", "the function"),
        ("SELECT ISNULL(name, 'x') AS n FROM Emp", "SELECT 1 AS n FROM Emp", "ISNULL over 2 argument"),
        // `<=>` is compared as `=` is: within one kind, and where no key rounds a side.
        ("SELECT id FROM Emp WHERE name <=> 1", whole, "a conversion"),
        ("SELECT id FROM Emp WHERE id <=> 1.5", whole, "holds as written"),
        ("SELECT e.id FROM Emp e JOIN Emp f ON e.dept <=> f.salary", whole, "of one scale"),
        ("SELECT id FROM Emp WHERE dept <=> (SELECT 1 LIMIT 1)", whole, "a subquery that reads no table"),
        // A join without ON right before another join: MySQL reads the chain from the left, and the
        // parser makes one join of the last two.
        ("SELECT e.id FROM Emp e JOIN Dept d JOIN Dept f ON f.id = e.dept", whole, "a join with no ON right before another join"),
    ] {
        refused(a, b, fragment);
    }
    // In a DATE column declared NOT NULL, `ISNULL` finds the zero date, as `IS NULL` does. `<=> NULL`
    // does not, over a column or an aggregate, and is read. Over an `IF` that returns an
    // aggregate's date it does, and such an `IF` is refused, as a `CASE` is.
    let dated = "CREATE TABLE z (id INT PRIMARY KEY, d DATE NOT NULL);
                 CREATE TABLE k (id INT PRIMARY KEY, a INT);";
    let got = mysql_over(dated, "SELECT id FROM z WHERE ISNULL(d)", "SELECT id FROM z WHERE 1 = 0");
    let (_, why) = refusal_of(got, "ISNULL(d)");
    assert!(why.contains("0000-00-00"), "{why}");
    mysql_over(dated, "SELECT id FROM z WHERE d <=> NULL", "SELECT id FROM z WHERE 1 = 0")
        .unwrap_or_else(|e| panic!("d <=> NULL refused: {e}"));
    let derived = "SELECT k.id FROM k JOIN (SELECT MIN(d) AS m FROM z) q";
    mysql_over(dated, &format!("{derived} WHERE q.m <=> NULL"), "SELECT id FROM k WHERE 1 = 0")
        .unwrap_or_else(|e| panic!("q.m <=> NULL refused: {e}"));
    for a in [format!("{derived} WHERE IF(TRUE, q.m, NULL) <=> NULL"), format!("{derived} WHERE IFNULL(q.m, DATE '2030-01-01') <=> NULL")] {
        let (_, why) = refusal_of(mysql_over(dated, &a, "SELECT id FROM k"), &a);
        assert!(why.contains("that may be the value of MIN or MAX over a column"), "{a}\n  refused for: {why}");
    }
    // MySQL's CONCAT is NULL past `max_allowed_packet`. The dialect bounds a string by the
    // characters it may have, and a TEXT may have 65,535 of one byte each, so six doublings stay
    // under the bound it keeps, and the seventh does not.
    let long = "CREATE TABLE note (id INT PRIMARY KEY, body TEXT);";
    let doubled = |times: usize| {
        let mut q = "SELECT body AS c0 FROM note".to_string();
        for i in 1..=times {
            q = format!("SELECT CONCAT(c{}, c{}) AS c{i} FROM ({q}) t{i}", i - 1, i - 1);
        }
        q
    };
    mysql_over(long, &doubled(6), &doubled(6)).unwrap_or_else(|e| panic!("six doublings refused: {e}"));
    let (_, why) = refusal_of(mysql_over(long, &doubled(7), &doubled(7)), "seven doublings");
    assert!(why.contains("longer than MySQL makes a string"), "{why}");
}

/// The integer a condition is: 1 where it holds, 0 where it does not, NULL where it is neither.
const INT_OF: &str = "CASE WHEN {c} THEN 1 WHEN NOT ({c}) THEN 0 ELSE NULL END";

fn int_of(c: &str) -> String {
    INT_OF.replace("{c}", c)
}

/// To MySQL a condition is the integer 1 or 0 where a value is read, and a number is a condition
/// where one is read, true where it is not 0. Each such pair lowers to the plan of the pair that
/// writes the integer or the test out: `CASE WHEN c THEN 1 WHEN NOT (c) THEN 0 ELSE NULL END`, and
/// `v <> 0`.
#[test]
fn a_condition_is_the_integer_mysql_makes_of_it() {
    let rows: Vec<(String, String)> = [
        // A value where a condition is read.
        ("SELECT id FROM Emp WHERE dept", "SELECT id FROM Emp WHERE dept <> 0".to_string()),
        ("SELECT id FROM Emp WHERE salary", "SELECT id FROM Emp WHERE salary <> 0".to_string()),
        ("SELECT id FROM Emp WHERE NOT dept", "SELECT id FROM Emp WHERE NOT (dept <> 0)".to_string()),
        ("SELECT id FROM Emp WHERE dept AND salary - 1", "SELECT id FROM Emp WHERE dept <> 0 AND (salary - 1) <> 0".to_string()),
        ("SELECT id FROM Emp WHERE dept OR id = 1", "SELECT id FROM Emp WHERE dept <> 0 OR id = 1".to_string()),
        ("SELECT id FROM Emp WHERE 1", "SELECT id FROM Emp WHERE 1 <> 0".to_string()),
        ("SELECT id FROM Emp WHERE dept IS TRUE", "SELECT id FROM Emp WHERE (dept <> 0) IS TRUE".to_string()),
        ("SELECT id FROM Emp WHERE salary IS NOT FALSE", "SELECT id FROM Emp WHERE (salary <> 0) IS NOT FALSE".to_string()),
        ("SELECT id FROM Emp WHERE (SELECT MAX(id) FROM Dept)", "SELECT id FROM Emp WHERE (SELECT MAX(id) FROM Dept) <> 0".to_string()),
        ("SELECT e.id FROM Emp e JOIN Dept d ON d.id", "SELECT e.id FROM Emp e JOIN Dept d ON d.id <> 0".to_string()),
        ("SELECT e.id FROM Emp e LEFT JOIN Dept d ON e.dept", "SELECT e.id FROM Emp e LEFT JOIN Dept d ON e.dept <> 0".to_string()),
        (
            "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept HAVING SUM(salary)",
            "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept HAVING SUM(salary) <> 0".to_string(),
        ),
        (
            "SELECT CASE WHEN dept THEN 1 ELSE 0 END AS c FROM Emp",
            "SELECT CASE WHEN dept <> 0 THEN 1 ELSE 0 END AS c FROM Emp".to_string(),
        ),
        ("SELECT IF(dept, 'a', 'b') AS n FROM Emp", "SELECT CASE WHEN dept <> 0 THEN 'a' ELSE 'b' END AS n FROM Emp".to_string()),
        // A condition where a value is read.
        ("SELECT salary > 10 AS rich FROM Emp", format!("SELECT {} AS rich FROM Emp", int_of("salary > 10"))),
        ("SELECT SUM(dept = 1) AS n FROM Emp", format!("SELECT SUM({}) AS n FROM Emp", int_of("dept = 1"))),
        ("SELECT COUNT(dept = 1 OR NULL) AS n FROM Emp", format!("SELECT COUNT({}) AS n FROM Emp", int_of("dept = 1 OR NULL"))),
        ("SELECT MAX(name IS NULL) AS n FROM Emp", format!("SELECT MAX({}) AS n FROM Emp", int_of("name IS NULL"))),
        (
            "SELECT id FROM Emp WHERE (salary > 10) = (dept > 1)",
            format!("SELECT id FROM Emp WHERE {} = {}", int_of("salary > 10"), int_of("dept > 1")),
        ),
        ("SELECT id FROM Emp WHERE (dept = 1) + 1 = 2", format!("SELECT id FROM Emp WHERE {} + 1 = 2", int_of("dept = 1"))),
        ("SELECT id, -(dept = 1) AS m FROM Emp", format!("SELECT id, -{} AS m FROM Emp", int_of("dept = 1"))),
        (
            "SELECT id FROM Emp ORDER BY dept IS NULL, id LIMIT 1",
            format!("SELECT id FROM Emp ORDER BY {}, id LIMIT 1", int_of("dept IS NULL")),
        ),
        (
            "SELECT dept > 1 AS g, COUNT(*) AS n FROM Emp GROUP BY dept > 1",
            format!("SELECT {} AS g, COUNT(*) AS n FROM Emp GROUP BY {}", int_of("dept > 1"), int_of("dept > 1")),
        ),
        ("SELECT DISTINCT dept IN (1, 2) AS x FROM Emp", format!("SELECT DISTINCT {} AS x FROM Emp", int_of("dept IN (1, 2)"))),
        ("SELECT COALESCE(dept = id, 2) AS x FROM Emp", format!("SELECT COALESCE({}, 2) AS x FROM Emp", int_of("dept = id"))),
        ("SELECT id, NOT dept AS n FROM Emp", format!("SELECT id, {} AS n FROM Emp", int_of("NOT (dept <> 0)"))),
        ("SELECT ISNULL(name) AS n FROM Emp", format!("SELECT {} AS n FROM Emp", int_of("name IS NULL"))),
        ("SELECT name <=> 'x' AS n FROM Emp", format!("SELECT {} AS n FROM Emp", int_of("name <=> 'x'"))),
        (
            "SELECT EXISTS (SELECT 1 FROM Dept WHERE Dept.id = Emp.dept) AS n FROM Emp",
            format!("SELECT {} AS n FROM Emp", int_of("EXISTS (SELECT 1 FROM Dept WHERE Dept.id = Emp.dept)")),
        ),
        (
            "SELECT IF(dept = 1, name = 'x', 0) AS n FROM Emp",
            format!("SELECT CASE WHEN dept = 1 THEN {} ELSE 0 END AS n FROM Emp", int_of("name = 'x'")),
        ),
        (
            "SELECT id FROM Emp WHERE CASE dept WHEN id = 1 THEN 1 ELSE 0 END = 1",
            format!("SELECT id FROM Emp WHERE CASE dept WHEN {} THEN 1 ELSE 0 END = 1", int_of("id = 1")),
        ),
        // `TRUE` and `FALSE` are 1 and 0.
        ("SELECT TRUE AS t, FALSE AS f FROM Emp", "SELECT 1 AS t, 0 AS f FROM Emp".to_string()),
        ("SELECT id FROM Emp WHERE dept = TRUE", "SELECT id FROM Emp WHERE dept = 1".to_string()),
        ("SELECT id FROM Emp WHERE dept IN (FALSE, 2)", "SELECT id FROM Emp WHERE dept IN (0, 2)".to_string()),
        // A chain the two grammars group alike is read as it stands.
        ("SELECT id FROM Emp WHERE NOT dept = 1", "SELECT id FROM Emp WHERE NOT (dept = 1)".to_string()),
        ("SELECT id FROM Emp WHERE dept = 1 IS TRUE", "SELECT id FROM Emp WHERE (dept = 1) IS TRUE".to_string()),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b))
    .collect();
    for (my, spelled) in &rows {
        let plan = mysql(my, spelled).unwrap_or_else(|e| panic!("{my}\n{spelled}\n  refused: {e}"));
        let q = queries(&plan);
        assert_eq!(q[0], q[1], "{my}\n{spelled}");
    }
    // In a DATE column declared NOT NULL, `IS NULL` finds the zero date, and so does the integer of
    // one.
    let dated = "CREATE TABLE z (id INT PRIMARY KEY, d DATE NOT NULL);";
    let (_, why) = refusal_of(mysql_over(dated, "SELECT id, d IS NULL AS n FROM z", "SELECT id, 0 AS n FROM z"), "d IS NULL");
    assert!(why.contains("0000-00-00"), "{why}");
}

/// The node of `plan` whose operator is `op`, the first a walk meets.
fn node<'a>(plan: &'a Value, op: &str) -> Option<&'a Value> {
    match plan {
        Value::Object(m) if m.get("operator").and_then(Value::as_str) == Some(op) => Some(plan),
        Value::Object(m) => m.values().find_map(|v| node(v, op)),
        Value::Array(a) => a.iter().find_map(|v| node(v, op)),
        _ => None,
    }
}

/// MySQL's dates in the plan's terms. A date written out in a string is that date where it is
/// compared with one, and against a date and a time its midnight. `DATE_SUB`, `ADDDATE`, `SUBDATE`
/// and `+`/`-` `INTERVAL n DAY` are `DATE_ADD` by a day count, of the opposite sign where they
/// subtract, and `DATE` of a date is the date. Each MySQL form lowers to the plan of the form beside
/// it, and `DATE_ADD`, `DATEDIFF` and the day of a date and a time are functions of their own,
/// which every prover reads as functions and nothing more: MySQL's are NULL on dates past
/// `9999-12-31` and on the zero date.
#[test]
fn a_date_is_what_mysql_makes_of_it() {
    for (my, spelled) in [
        // A date written out in a string, compared with a date.
        ("SELECT id FROM Emp WHERE hired = '2020-01-31'", "SELECT id FROM Emp WHERE hired = DATE '2020-01-31'"),
        ("SELECT id FROM Emp WHERE '2020-01-31' < hired", "SELECT id FROM Emp WHERE DATE '2020-01-31' < hired"),
        (
            "SELECT id FROM Emp WHERE hired BETWEEN '2020-01-01' AND '2020-12-31'",
            "SELECT id FROM Emp WHERE hired BETWEEN DATE '2020-01-01' AND DATE '2020-12-31'",
        ),
        (
            "SELECT id FROM Emp WHERE hired IN ('2020-01-31', '2020-02-29')",
            "SELECT id FROM Emp WHERE hired IN (DATE '2020-01-31', DATE '2020-02-29')",
        ),
        ("SELECT id FROM Emp WHERE hired <=> '2020-01-31'", "SELECT id FROM Emp WHERE hired <=> DATE '2020-01-31'"),
        (
            "SELECT CASE hired WHEN '2020-01-31' THEN 1 ELSE 0 END AS c FROM Emp",
            "SELECT CASE hired WHEN DATE '2020-01-31' THEN 1 ELSE 0 END AS c FROM Emp",
        ),
        (
            "SELECT dept FROM Emp GROUP BY dept HAVING MAX(hired) > '2020-01-31'",
            "SELECT dept FROM Emp GROUP BY dept HAVING MAX(hired) > DATE '2020-01-31'",
        ),
        // Against a date and a time, the time written out, or the midnight of the date.
        (
            "SELECT id FROM Emp WHERE seen < '2020-01-31 10:00:00'",
            "SELECT id FROM Emp WHERE seen < TIMESTAMP '2020-01-31 10:00:00'",
        ),
        ("SELECT id FROM Emp WHERE seen >= '2020-01-31'", "SELECT id FROM Emp WHERE seen >= TIMESTAMP '2020-01-31 00:00:00'"),
        // A date moved by days.
        ("SELECT DATE_SUB(hired, INTERVAL 3 DAY) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL -3 DAY) AS d FROM Emp"),
        ("SELECT DATE_SUB(hired, INTERVAL -3 DAY) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL 3 DAY) AS d FROM Emp"),
        ("SELECT hired + INTERVAL 3 DAY AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL 3 DAY) AS d FROM Emp"),
        ("SELECT hired - INTERVAL 3 DAY AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL -3 DAY) AS d FROM Emp"),
        ("SELECT hired - INTERVAL -3 DAY AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL 3 DAY) AS d FROM Emp"),
        ("SELECT ADDDATE(hired, 3) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL 3 DAY) AS d FROM Emp"),
        ("SELECT ADDDATE(hired, INTERVAL 3 DAY) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL 3 DAY) AS d FROM Emp"),
        ("SELECT SUBDATE(hired, 3) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL -3 DAY) AS d FROM Emp"),
        ("SELECT SUBDATE(hired, INTERVAL 3 DAY) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL -3 DAY) AS d FROM Emp"),
        ("SELECT date_add(hired, interval 3 day) AS d FROM Emp", "SELECT DATE_ADD(hired, INTERVAL 3 DAY) AS d FROM Emp"),
        ("SELECT seen + INTERVAL 1 DAY AS d FROM Emp", "SELECT DATE_ADD(seen, INTERVAL 1 DAY) AS d FROM Emp"),
        (
            "SELECT id FROM Emp WHERE hired + INTERVAL 1 DAY <= '2020-01-31'",
            "SELECT id FROM Emp WHERE DATE_ADD(hired, INTERVAL 1 DAY) <= DATE '2020-01-31'",
        ),
        (
            "SELECT id FROM Emp WHERE hired > DATE '2020-01-01' - INTERVAL 1 DAY",
            "SELECT id FROM Emp WHERE hired > DATE_SUB(DATE '2020-01-01', INTERVAL 1 DAY)",
        ),
        // The day of a date, and of a date and a time.
        ("SELECT DATE(hired) AS d FROM Emp", "SELECT hired AS d FROM Emp"),
        ("SELECT DATEDIFF(seen, hired) AS n FROM Emp", "SELECT DATEDIFF(DATE(seen), hired) AS n FROM Emp"),
        ("SELECT DATEDIFF('2020-01-31', hired) AS n FROM Emp", "SELECT DATEDIFF(DATE '2020-01-31', hired) AS n FROM Emp"),
        // A string against dates and times only, in IN and BETWEEN, is compared with each as `=` and
        // `<=` compare it; a simple CASE over a date compares a string in a WHEN as a date.
        (
            "SELECT id FROM Emp WHERE '2020-01-31' IN (hired, seen)",
            "SELECT id FROM Emp WHERE DATE '2020-01-31' = hired OR TIMESTAMP '2020-01-31 00:00:00' = seen",
        ),
        (
            "SELECT id FROM Emp WHERE '2020-01-31' BETWEEN hired AND hired",
            "SELECT id FROM Emp WHERE DATE '2020-01-31' >= hired AND DATE '2020-01-31' <= hired",
        ),
        (
            "SELECT CASE seen WHEN '2020-01-31' THEN 1 ELSE 0 END AS c FROM Emp",
            "SELECT CASE seen WHEN TIMESTAMP '2020-01-31 00:00:00' THEN 1 ELSE 0 END AS c FROM Emp",
        ),
        // A date written out in a string, moved by days, is the string MySQL computes of it.
        ("SELECT DATE_ADD('2020-01-31', INTERVAL 1 DAY) AS d FROM Emp", "SELECT '2020-02-01' AS d FROM Emp"),
        ("SELECT DATE_SUB('2019-07-27', INTERVAL 30 DAY) AS d FROM Emp", "SELECT '2019-06-27' AS d FROM Emp"),
        ("SELECT '2020-02-28' + INTERVAL 1 DAY AS d FROM Emp", "SELECT '2020-02-29' AS d FROM Emp"),
        ("SELECT '1900-03-01' - INTERVAL 1 DAY AS d FROM Emp", "SELECT '1900-02-28' AS d FROM Emp"),
        ("SELECT ADDDATE('2019-12-31', 1) AS d FROM Emp", "SELECT '2020-01-01' AS d FROM Emp"),
        ("SELECT SUBDATE('2000-03-01', 1) AS d FROM Emp", "SELECT '2000-02-29' AS d FROM Emp"),
        ("SELECT ADDDATE('1582-10-04', 1) AS d FROM Emp", "SELECT '1582-10-05' AS d FROM Emp"),
        ("SELECT ADDDATE('1000-01-02', -1) AS d FROM Emp", "SELECT '1000-01-01' AS d FROM Emp"),
        ("SELECT ADDDATE('9999-12-30', 1) AS d FROM Emp", "SELECT '9999-12-31' AS d FROM Emp"),
        ("SELECT ADDDATE('2020-01-31', 0) AS d FROM Emp", "SELECT '2020-01-31' AS d FROM Emp"),
        ("SELECT ADDDATE('1000-01-01', 3287181) AS d FROM Emp", "SELECT '9999-12-31' AS d FROM Emp"),
        (
            "SELECT DATE_ADD(DATE_ADD('2020-01-30', INTERVAL 1 DAY), INTERVAL 1 DAY) AS d FROM Emp",
            "SELECT '2020-02-01' AS d FROM Emp",
        ),
        (
            "SELECT id FROM Emp WHERE hired >= DATE_SUB('2019-07-27', INTERVAL 29 DAY)",
            "SELECT id FROM Emp WHERE hired >= DATE '2019-06-28'",
        ),
        (
            "SELECT DATEDIFF(DATE_ADD('2020-01-31', INTERVAL 1 DAY), hired) AS n FROM Emp",
            "SELECT DATEDIFF(DATE '2020-02-01', hired) AS n FROM Emp",
        ),
    ] {
        let plan = mysql(my, spelled).unwrap_or_else(|e| panic!("{my}\n{spelled}\n  refused: {e}"));
        let q = queries(&plan);
        assert_eq!(q[0], q[1], "{my}\n{spelled}");
    }
    // Read as MySQL reads them, each over itself.
    for q in [
        // The day of a date moved by days.
        "SELECT DATE(seen - INTERVAL 1 DAY) AS d FROM Emp",
        // The day of an aggregate's date is NULL or the zero date, of which DATEDIFF is NULL.
        "SELECT DATEDIFF(MAX(seen), MIN(hired)) AS n FROM Emp",
        "SELECT DATEDIFF(DATE(MAX(hired)), DATE '2020-01-01') AS n FROM Emp",
        // A spelling matched with another of the same direction, or with itself.
        "SELECT DATE_SUB(hired, INTERVAL 1 DAY) AS d FROM Emp GROUP BY hired - INTERVAL 1 DAY",
        "SELECT ADDDATE(hired, 1) AS d FROM Emp GROUP BY DATE_ADD(hired, INTERVAL 1 DAY)",
        "SELECT IFNULL(dept, 0) AS d FROM Emp GROUP BY IFNULL(dept, 0)",
        "SELECT DISTINCT IF(dept > 1, 1, 0) AS d FROM Emp ORDER BY IF(dept > 1, 1, 0)",
        "SELECT DATE(hired) AS d, COUNT(*) AS c FROM Emp GROUP BY hired",
        // Spellings MySQL matches with one another on the reference server: a column with or
        // without its table, a name in any case or in backticks, parentheses, a string in double
        // quotes, AND grouped otherwise; a move of a date written out (a move of one, two of two
        // dates), and a CONCAT over a CONCAT, each spelled alike; a condition read as an integer
        // with itself; a key that is an alias.
        "SELECT DATEDIFF(Emp.Hired, '2019-01-05') AS n FROM Emp GROUP BY datediff(hired, '2019-01-05')",
        "SELECT (DATEDIFF(`hired`, '2019-01-05')) AS n FROM Emp GROUP BY DATEDIFF((hired), '2019-01-05')",
        "SELECT CONCAT(name, \"x\") AS s FROM Emp GROUP BY CONCAT(name, 'x')",
        "SELECT (dept > 0 AND id > 0) AND salary > 0 AS b FROM Emp GROUP BY dept > 0 AND (id > 0 AND salary > 0)",
        "SELECT CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 1 DAY)) AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 1 DAY))",
        "SELECT CONCAT(name, DATE_ADD(DATE_ADD('2019-01-05', INTERVAL 1 DAY), INTERVAL 0 DAY)) AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD(DATE_ADD('2019-01-05', INTERVAL 1 DAY), INTERVAL 0 DAY))",
        "SELECT CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 2 DAY), DATE_ADD('2019-01-05', INTERVAL 3 DAY)) AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 2 DAY), DATE_ADD('2019-01-05', INTERVAL 3 DAY))",
        "SELECT CONCAT((CONCAT(name, '-')), name) AS s FROM Emp GROUP BY concat(CONCAT(name, '-'), name)",
        "SELECT (dept = id) + 1 AS b FROM Emp GROUP BY (dept = id) + 1",
        "SELECT ADDDATE(hired, 1) AS d, COUNT(*) AS c FROM Emp GROUP BY d",
        "SELECT DISTINCT hired = '2019-01-05' AS b FROM Emp ORDER BY hired = '2019-01-05' LIMIT 3",
        "SELECT dept, COUNT(*) AS c FROM Emp GROUP BY dept ORDER BY Emp.dept LIMIT 2",
        // MySQL reads a call where a blank stands between `(` and any other of its dates.
        "SELECT DATEDIFF (hired, hired) AS n, DATE (seen) AS d FROM Emp",
    ] {
        mysql(q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
    }
    for (q, op, ty) in [
        ("SELECT DATE_ADD(hired, INTERVAL 1 DAY) AS d FROM Emp", "q_my_adddays_date", "DATE"),
        ("SELECT seen - INTERVAL 1 DAY AS d FROM Emp", "q_my_adddays_timestamp", "TIMESTAMP"),
        ("SELECT DATEDIFF(hired, hired) AS n FROM Emp", "q_my_datediff", "INTEGER"),
        ("SELECT DATE(seen) AS d FROM Emp", "q_my_date_timestamp", "DATE"),
    ] {
        let plan = mysql(q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
        let found = node(&queries(&plan)[0], op).unwrap_or_else(|| panic!("{q}: no {op} in {plan}"));
        assert_eq!(found["type"], ty, "{q}");
    }
    // Where it is NULL is the function's own, so a test of it is read over a NOT NULL column too:
    // MySQL's `DATE_ADD` of `9999-12-31` is NULL.
    let dated = "CREATE TABLE z (id INT PRIMARY KEY, d DATE NOT NULL);";
    mysql_over(dated, "SELECT id FROM z WHERE DATE_ADD(d, INTERVAL 1 DAY) IS NULL", "SELECT id FROM z WHERE 1 = 0")
        .unwrap_or_else(|e| panic!("refused: {e}"));
    let whole = "SELECT id FROM Emp";
    let one = "SELECT hired AS d FROM Emp";
    for (a, b, fragment) in [
        // MySQL reads the rest of the expression as what an INTERVAL written first is added to.
        ("SELECT INTERVAL 1 DAY + hired AS d FROM Emp", one, "an INTERVAL before the date"),
        ("SELECT id FROM Emp WHERE INTERVAL 1 DAY + hired <=> seen", whole, "an INTERVAL before the date"),
        ("SELECT INTERVAL 1 DAY AS d FROM Emp", one, "INTERVAL"),
        ("SELECT hired + INTERVAL 1 DAY * 2 AS d FROM Emp", one, "INTERVAL"),
        // Of a unit other than a day the result is another type, or moves by other rules.
        ("SELECT DATE_ADD(hired, INTERVAL 1 MONTH) AS d FROM Emp", one, "INTERVAL n DAY"),
        ("SELECT DATE_ADD(hired, INTERVAL 1 HOUR) AS d FROM Emp", one, "INTERVAL n DAY"),
        ("SELECT hired - INTERVAL 1 YEAR AS d FROM Emp", one, "INTERVAL n DAY"),
        // A day count other than a whole number written out MySQL rounds or reads by its own rules.
        ("SELECT DATE_ADD(hired, INTERVAL '1' DAY) AS d FROM Emp", one, "the string '1' after INTERVAL"),
        ("SELECT DATE_ADD(hired, INTERVAL dept DAY) AS d FROM Emp", one, "the day count"),
        ("SELECT DATE_ADD(hired, INTERVAL 1.5 DAY) AS d FROM Emp", one, "the day count"),
        ("SELECT DATE_ADD(hired, INTERVAL 1 + 1 DAY) AS d FROM Emp", one, "the day count"),
        ("SELECT DATE_ADD(hired, INTERVAL 1234567890 DAY) AS d FROM Emp", one, "the day count"),
        ("SELECT ADDDATE(hired, dept) AS d FROM Emp", one, "the day count"),
        ("SELECT SUBDATE(hired, '1') AS d FROM Emp", one, "the day count"),
        ("SELECT DATE_ADD(hired, 1) AS d FROM Emp", one, "without an INTERVAL"),
        ("SELECT DATE_ADD(hired) AS d FROM Emp", one, "DATE_ADD over 1 argument"),
        // Of a string MySQL returns a string, which is followed where it is a date written out, and
        // other values it converts.
        ("SELECT DATE_ADD(name, INTERVAL 1 DAY) AS d FROM Emp", one, "of a value of type VARCHAR"),
        ("SELECT DATE_ADD('2020-1-31', INTERVAL 1 DAY) AS d FROM Emp", one, "of a value of type VARCHAR"),
        ("SELECT DATE_ADD('2020-01-31 10:00:00', INTERVAL 1 DAY) AS d FROM Emp", one, "of a value of type VARCHAR"),
        ("SELECT DATE_ADD('1000-01-01', INTERVAL -1 DAY) AS d FROM Emp", one, "from 1000-01-01 on"),
        ("SELECT '9999-12-31' + INTERVAL 1 DAY AS d FROM Emp", one, "past 9999-12-31"),
        ("SELECT ADDDATE('2020-01-31', 999999999) AS d FROM Emp", one, "past 9999-12-31"),
        ("SELECT DATE_ADD(dept, INTERVAL 1 DAY) AS d FROM Emp", one, "of a value of type INTEGER"),
        // `DATEDIFF` and `DATE` read a string or a number as a date by rules of their own.
        ("SELECT DATEDIFF(name, hired) AS n FROM Emp", "SELECT 1 AS n FROM Emp", "DATEDIFF over a value of type VARCHAR"),
        ("SELECT DATEDIFF(hired, dept) AS n FROM Emp", "SELECT 1 AS n FROM Emp", "DATEDIFF over a value of type INTEGER"),
        (
            "SELECT DATEDIFF(hired, '2020-01-31 10:00:00') AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a value of type VARCHAR",
        ),
        ("SELECT DATE(name) AS d FROM Emp", one, "DATE over a value of type VARCHAR"),
        // What a date moved by days may be, the zero date, is held to the rules a column's is.
        (
            "SELECT dept FROM Emp GROUP BY dept HAVING COALESCE(MIN(hired + INTERVAL 1 DAY), DATE '2000-01-01') < DATE '2020-01-01'",
            "SELECT dept FROM Emp GROUP BY dept",
            "a COALESCE or IFNULL",
        ),
        (
            "SELECT id FROM Emp WHERE hired < (SELECT MAX(hired - INTERVAL 1 DAY) FROM Emp)",
            whole,
            "a scalar subquery that returns a DATE or a DATETIME",
        ),
        // A string beside a date in IN or BETWEEN, with another value that is no date: MySQL
        // compares all of them as dates and times. A simple CASE over a string compares as strings.
        ("SELECT id FROM Emp WHERE '2020-01-31' IN (hired, '2020-1-31')", whole, "a string compared by IN or BETWEEN"),
        ("SELECT id FROM Emp WHERE '2020-01-31' NOT IN (hired, name)", whole, "a string compared by IN or BETWEEN"),
        ("SELECT id FROM Emp WHERE '2020-01-31' BETWEEN '2020-1-01' AND hired", whole, "a string compared by IN or BETWEEN"),
        ("SELECT id FROM Emp WHERE name BETWEEN hired AND '2020-12-31'", whole, "a string compared by IN or BETWEEN"),
        (
            "SELECT CASE '2020-01-31' WHEN seen THEN 1 ELSE 0 END AS c FROM Emp",
            "SELECT 0 AS c FROM Emp",
            "a simple CASE over a string with a date in a WHEN",
        ),
        (
            "SELECT CASE '2020-01-31' WHEN TIMESTAMP '2020-01-31 00:00:00' THEN 1 ELSE 0 END AS c FROM Emp",
            "SELECT 0 AS c FROM Emp",
            "a simple CASE over a string with a date in a WHEN",
        ),
        (
            "SELECT CASE name WHEN 'x' THEN 1 WHEN hired THEN 2 END AS c FROM Emp",
            "SELECT 0 AS c FROM Emp",
            "a simple CASE over a string with a date in a WHEN",
        ),
        // A date moved to a day before 0001-01-01 is MySQL's computed zero date, which DATEDIFF and
        // DATE_ADD read otherwise than the zero date of a column, and which a table MySQL writes
        // turns into that one. Moved back, or moved forward from a date of the year 0, which a
        // plain INSERT stores: ADDDATE('0000-01-01', 1) is the zero date.
        (
            "SELECT DATEDIFF(hired - INTERVAL 1 DAY, DATE '2000-01-01') AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a date moved by days, which may land before 0001-01-01",
        ),
        (
            "SELECT DATEDIFF(ADDDATE(hired, 1), DATE '2000-01-01') AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a date moved by days",
        ),
        ("SELECT DATEDIFF(hired + INTERVAL 1 DAY, hired) AS n FROM Emp", "SELECT 1 AS n FROM Emp", "DATEDIFF over a date moved"),
        (
            "SELECT DATE_ADD(DATE_ADD(hired, INTERVAL 1 DAY), INTERVAL -1 DAY) AS d FROM Emp",
            one,
            "DATE_ADD or DATE_SUB over a date moved by days",
        ),
        (
            "SELECT DATEDIFF(seen, SUBDATE(hired, dept - dept + 1)) AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "the day count",
        ),
        (
            "SELECT DATEDIFF(DATE(seen - INTERVAL 1 DAY), hired) AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a date moved by days",
        ),
        (
            "SELECT DATEDIFF(DATE(hired - INTERVAL 1 DAY), hired) AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a date moved by days",
        ),
        (
            "SELECT DATE_ADD(DATE_SUB(hired, INTERVAL 1 DAY), INTERVAL 1 DAY) AS d FROM Emp",
            one,
            "DATE_ADD or DATE_SUB over a date moved by days",
        ),
        (
            "SELECT DATEDIFF(z.v, DATE '2000-01-01') AS n FROM (SELECT ADDDATE(hired, -1) AS v FROM Emp) z",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a date moved by days",
        ),
        (
            "SELECT DATEDIFF(MIN(hired - INTERVAL 2 DAY), DATE '2000-01-01') AS n FROM Emp",
            "SELECT 1 AS n FROM Emp",
            "DATEDIFF over a date moved by days",
        ),
        // The day of an aggregate's date: of the zero date it is NULL on some of MySQL's paths.
        ("SELECT DATE(MIN(hired)) AS d FROM Emp", one, "DATE over a DATE or a DATETIME that may be the value of MIN or MAX"),
        (
            "SELECT dept FROM Emp GROUP BY dept HAVING DATE(MAX(seen)) > DATE '2020-01-01'",
            "SELECT dept FROM Emp GROUP BY dept",
            "DATE over a DATE or a DATETIME that may be the value of MIN or MAX",
        ),
        (
            "SELECT q.d FROM (SELECT DATE(MIN(seen)) AS d FROM Emp GROUP BY dept) q",
            "SELECT hired AS d FROM Emp",
            "DATE over a DATE or a DATETIME that may be the value of MIN or MAX",
        ),
        // MySQL matches a select item with a key as each is spelled: `d` is not grouped by
        // `DATE(d)`, nor `ADDDATE(d, -1)` by `SUBDATE(d, 1)`, nor IFNULL by COALESCE, nor IF by CASE.
        ("SELECT hired AS d FROM Emp GROUP BY DATE(hired)", one, "functionally dependent"),
        (
            "SELECT SUBDATE(hired, 1) AS d FROM Emp GROUP BY ADDDATE(hired, -1)",
            one,
            "a date moved forward (DATE_ADD, ADDDATE, + INTERVAL) in a GROUP BY key and a date moved back",
        ),
        (
            "SELECT DATE_ADD(hired, INTERVAL 1 DAY) AS d FROM Emp GROUP BY DATE_SUB(hired, INTERVAL -1 DAY)",
            one,
            "a date moved back (DATE_SUB, SUBDATE, - INTERVAL) in a GROUP BY key and a date moved forward",
        ),
        (
            "SELECT COUNT(*) AS c FROM Emp GROUP BY ADDDATE(hired, -1) HAVING SUBDATE(hired, 1) > '2000-01-01'",
            "SELECT COUNT(*) AS c FROM Emp",
            "in a GROUP BY key and a date moved back (DATE_SUB, SUBDATE, - INTERVAL) in the select list or HAVING",
        ),
        (
            "SELECT COUNT(*) AS c FROM Emp GROUP BY ADDDATE(hired, -1) ORDER BY SUBDATE(hired, 1)",
            "SELECT COUNT(*) AS c FROM Emp",
            "in a GROUP BY key and a date moved back (DATE_SUB, SUBDATE, - INTERVAL) in ORDER BY",
        ),
        (
            "SELECT IFNULL(dept, 0) AS d FROM Emp GROUP BY COALESCE(dept, 0)",
            "SELECT dept AS d FROM Emp",
            "COALESCE in a GROUP BY key and IFNULL in the select list or HAVING",
        ),
        (
            "SELECT COALESCE(dept, 0) AS d FROM Emp GROUP BY IFNULL(dept, 0)",
            "SELECT dept AS d FROM Emp",
            "IFNULL in a GROUP BY key and COALESCE",
        ),
        (
            "SELECT IF(dept > 1, 1, 0) AS d FROM Emp GROUP BY CASE WHEN dept > 1 THEN 1 ELSE 0 END",
            "SELECT dept AS d FROM Emp",
            "CASE in a GROUP BY key and IF",
        ),
        (
            "SELECT DISTINCT IFNULL(dept, 0) AS d FROM Emp ORDER BY COALESCE(dept, 0)",
            "SELECT dept AS d FROM Emp",
            "IFNULL in the select list of a SELECT DISTINCT and COALESCE in ORDER BY",
        ),
        // A key that is an alias is its item to MySQL.
        (
            "SELECT ADDDATE(hired, 1) AS d, DATE_SUB(hired, INTERVAL -1 DAY) AS e FROM Emp GROUP BY d",
            "SELECT hired AS d, hired AS e FROM Emp",
            "a date moved forward (DATE_ADD, ADDDATE, + INTERVAL) in a GROUP BY key and a date moved back",
        ),
        (
            "SELECT IFNULL(dept, 0) AS d, COALESCE(dept, 0) AS e FROM Emp GROUP BY d",
            "SELECT dept AS d, dept AS e FROM Emp",
            "IFNULL in a GROUP BY key and COALESCE",
        ),
        // A date written out moved by days is the date it gives, to the lowering and not to
        // MySQL's matching; nor is one such move another that gives the same date.
        (
            "SELECT CONCAT(name, '2019-01-06') AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 1 DAY))",
            "SELECT name AS s FROM Emp",
            "a date written out moved by days",
        ),
        (
            "SELECT CONCAT(name, DATE_ADD('2019-01-04', INTERVAL 2 DAY)) AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 1 DAY))",
            "SELECT name AS s FROM Emp",
            "spelled apart, that give one date",
        ),
        // Two such moves that give one date, crossed between the key and the item, are written as
        // one text; and a move of such a move is one too.
        (
            "SELECT CONCAT(name, DATE_ADD('2019-01-06', INTERVAL 1 DAY), DATE_ADD('2019-01-05', INTERVAL 2 DAY)) AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 2 DAY), DATE_ADD('2019-01-06', INTERVAL 1 DAY))",
            "SELECT name AS s FROM Emp",
            "spelled apart, that give one date",
        ),
        (
            "SELECT CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 1 DAY)) AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD(DATE_ADD('2019-01-05', INTERVAL 1 DAY), INTERVAL 0 DAY))",
            "SELECT name AS s FROM Emp",
            "spelled apart, that give one date",
        ),
        (
            "SELECT CONCAT(name, '2019-01-06') AS s FROM Emp GROUP BY CONCAT(name, DATE_ADD(DATE_ADD('2019-01-05', INTERVAL 1 DAY), INTERVAL 0 DAY))",
            "SELECT name AS s FROM Emp",
            "a date written out moved by days",
        ),
        (
            "SELECT CONCAT(name, DATE_ADD('2019-01-05', INTERVAL 1 DAY)) AS s, CONCAT(name, '2019-01-06') AS t FROM Emp GROUP BY s",
            "SELECT name AS s, name AS t FROM Emp",
            "a date written out moved by days",
        ),
        // The reader writes every CONCAT as one chain of `||`.
        (
            "SELECT CONCAT(CONCAT(name, name), name) AS s FROM Emp GROUP BY CONCAT(name, name, name)",
            "SELECT name AS s FROM Emp",
            "in a GROUP BY key and a CONCAT over a CONCAT in the select list or HAVING",
        ),
        (
            "SELECT CONCAT(name, CONCAT(name, name)) AS s FROM Emp GROUP BY CONCAT(name, name, name)",
            "SELECT name AS s FROM Emp",
            "in a GROUP BY key and a CONCAT over a CONCAT in the select list or HAVING",
        ),
        // Spellings the lowering makes one value of, which MySQL matches as written: a string and a
        // DATE literal, DATE() of a string and the string, the day DATEDIFF takes and DATE() of it,
        // BETWEEN and two comparisons, TRUE and 1, a condition read as an integer and the CASE that
        // says it; in a select item and in an ORDER BY with LIMIT, grouped or under DISTINCT.
        (
            "SELECT DATEDIFF(hired, DATE '2019-01-05') AS n FROM Emp GROUP BY DATEDIFF(hired, '2019-01-05')",
            "SELECT 1 AS n FROM Emp",
            "functionally dependent",
        ),
        (
            "SELECT hired = DATE '2019-01-05' AS b FROM Emp GROUP BY hired = '2019-01-05'",
            "SELECT 1 AS b FROM Emp",
            "functionally dependent",
        ),
        (
            "SELECT DATEDIFF(hired, DATE('2019-01-05')) AS n FROM Emp GROUP BY DATEDIFF(hired, '2019-01-05')",
            "SELECT 1 AS n FROM Emp",
            "functionally dependent",
        ),
        (
            "SELECT DATEDIFF(DATE(seen), '2019-01-05') AS n FROM Emp GROUP BY DATEDIFF(seen, '2019-01-05')",
            "SELECT 1 AS n FROM Emp",
            "functionally dependent",
        ),
        ("SELECT dept BETWEEN 1 AND 2 AS b FROM Emp GROUP BY dept >= 1 AND dept <= 2", "SELECT 1 AS b FROM Emp", "post-aggregate"),
        ("SELECT dept + TRUE AS n FROM Emp GROUP BY dept + 1", "SELECT 1 AS n FROM Emp", "functionally dependent"),
        (
            "SELECT (dept = id) + 1 AS n FROM Emp GROUP BY CASE WHEN dept = id THEN 1 WHEN NOT (dept = id) THEN 0 ELSE NULL END + 1",
            "SELECT 1 AS n FROM Emp",
            "functionally dependent",
        ),
        (
            "SELECT hired = DATE '2019-01-05' AS b, COUNT(*) AS c FROM Emp GROUP BY hired = DATE '2019-01-05' ORDER BY hired = '2019-01-05' LIMIT 3",
            "SELECT 1 AS b, 1 AS c FROM Emp",
            "an ORDER BY key of a grouped select",
        ),
        (
            "SELECT DISTINCT hired = DATE '2019-01-05' AS b FROM Emp ORDER BY hired = '2019-01-05' LIMIT 3",
            "SELECT 1 AS b FROM Emp",
            "of a SELECT DISTINCT, which no select item is written as",
        ),
        (
            "SELECT IFNULL(dept, 0) AS d FROM Emp GROUP BY COALESCE(dept, 0) UNION SELECT 1 AS d FROM Emp",
            "SELECT dept AS d FROM Emp",
            "COALESCE in a GROUP BY key and IFNULL",
        ),
        // A blank before `(`: `DATE_ADD (` is a syntax error to MySQL, `ADDDATE (` a call of a
        // function there is none of.
        ("SELECT DATE_ADD (hired, INTERVAL 1 DAY) AS d FROM Emp", one, "DATE_ADD followed by a blank and `(`"),
        ("SELECT date_sub (hired, INTERVAL 1 DAY) AS d FROM Emp", one, "date_sub followed by a blank and `(`"),
        ("SELECT ADDDATE (hired, 1) AS d FROM Emp", one, "ADDDATE followed by a blank and `(`"),
        ("SELECT SUBDATE/**/(hired, 1) AS d FROM Emp", one, "SUBDATE followed by a blank and `(`"),
    ] {
        refused(a, b, fragment);
    }
}

/// A `DECIMAL` holds 65 digits, 30 of them after the point. MySQL computes exactly while the result
/// is a number a `DECIMAL` holds and keeps what fits past that, so an operation whose result may be
/// wider is refused: the plan's numbers have no such limit.
/// MySQL's `/`, `DIV`, `%` and `AVG` in the plan's terms: functions of their own names, which every
/// prover reads as functions and nothing more (MySQL's are NULL of a zero divisor). `AVG(x)` is
/// `SUM(x) / COUNT(x)` and `MOD(a, b)` is `a % b`. `DIV` and `%` are exact, and read wherever a
/// value is. MySQL keeps more digits of a quotient than it shows (`1 / 3 = 0.3333` is false), and
/// which of them a query reads depends on how MySQL runs it, so a quotient is read only as shown:
/// a whole select item, passed on as it is, of a number of scale 0. Every query here was run on
/// MySQL 8.4.
#[test]
fn a_division_is_a_function_of_its_own() {
    let whole = "SELECT id FROM Emp";
    // Spellings MySQL computes alike lower to one plan.
    for (my, spelled) in [
        ("SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept", "SELECT dept, SUM(id) / COUNT(id) AS v FROM Emp GROUP BY dept"),
        ("SELECT AVG(DISTINCT dept) AS v FROM Emp", "SELECT SUM(DISTINCT dept) / COUNT(DISTINCT dept) AS v FROM Emp"),
        ("SELECT AVG (dept) AS v FROM Emp", "SELECT SUM(dept) / COUNT(dept) AS v FROM Emp"),
        ("SELECT id FROM Emp WHERE MOD(dept, 3) = 1", "SELECT id FROM Emp WHERE dept % 3 = 1"),
        ("SELECT dept % 3 AS m, COUNT(*) AS n FROM Emp GROUP BY MOD(dept, 3)", "SELECT dept % 3 AS m, COUNT(*) AS n FROM Emp GROUP BY dept % 3"),
    ] {
        let plan = mysql(my, spelled).unwrap_or_else(|e| panic!("{my}\n  refused: {e}"));
        assert_eq!(queries(&plan)[0], queries(&plan)[1], "{my}\n  does not lower as\n{spelled}");
    }
    // Each operator is a function of its own name, never PostgreSQL's.
    for (q, name) in [
        ("SELECT id, id / dept AS q FROM Emp", "q_my_div"),
        ("SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept", "q_my_div"),
        ("SELECT id, id DIV dept AS q FROM Emp", "q_my_intdiv"),
        ("SELECT id, id % dept AS r FROM Emp", "q_my_mod"),
        ("SELECT id, salary % 2 AS r FROM Emp", "q_my_mod"),
    ] {
        let plan = mysql(q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
        assert!(node(&plan, name).is_some(), "{q}: no {name} in {plan}");
        assert!(!plan.to_string().contains("q_arith_"), "{q}: PostgreSQL's arithmetic in {plan}");
    }
    // `DIV` and `%` are exact: read wherever a value is. A quotient is read as shown: a whole
    // select item, passed on through a derived table, a join, a filter or a sort by other keys,
    // of an integer, a sum of integers or a count, over any divisor; and `EXISTS` reads no value.
    for (a, b) in [
        ("SELECT id FROM Emp WHERE id DIV 2 = 1", "SELECT id FROM Emp WHERE id DIV 2 = 1 AND TRUE"),
        ("SELECT id FROM Emp WHERE salary DIV 2 > dept", "SELECT id FROM Emp WHERE dept < salary DIV 2"),
        ("SELECT id % 3 AS m, COUNT(*) AS n FROM Emp GROUP BY id % 3", "SELECT id % 3 AS m, COUNT(*) AS n FROM Emp GROUP BY 1"),
        ("SELECT id FROM Emp WHERE salary % 2 = 0.5", "SELECT id FROM Emp WHERE 0.5 = salary % 2"),
        ("SELECT id, id / salary AS q FROM Emp", "SELECT id, id / salary AS q FROM Emp WHERE TRUE"),
        ("SELECT COUNT(dept) / COUNT(*) AS r FROM Emp", "SELECT COUNT(dept) / COUNT(*) AS r FROM Emp WHERE TRUE"),
        ("SELECT x.q FROM (SELECT id, id / dept AS q FROM Emp) x WHERE x.id > 1", "SELECT id / dept AS q FROM Emp WHERE id > 1"),
        (
            "SELECT d.name, x.v FROM (SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept) x JOIN Dept d ON d.id = x.dept",
            "SELECT d.name, x.v FROM Dept d JOIN (SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept) x ON x.dept = d.id",
        ),
        ("SELECT id, id / dept AS q FROM Emp ORDER BY id LIMIT 2", "SELECT id, id / dept AS q FROM Emp ORDER BY id LIMIT 2"),
        ("SELECT id FROM Emp WHERE EXISTS (SELECT id / 2 FROM Dept)", "SELECT id FROM Emp WHERE EXISTS (SELECT 1 FROM Dept)"),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // A quotient anything reads on its way to the result.
    let read = "a quotient of `/` or `AVG` read";
    for (a, b) in [
        ("SELECT id FROM Emp WHERE id / dept > 1", whole),
        ("SELECT dept FROM Emp GROUP BY dept HAVING AVG(id) > 1", "SELECT dept FROM Emp GROUP BY dept"),
        ("SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept ORDER BY v DESC LIMIT 1", whole),
        ("SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept ORDER BY 2 DESC LIMIT 1", whole),
        ("SELECT id FROM Emp ORDER BY id / dept LIMIT 1", whole),
        ("SELECT DISTINCT id / dept AS q FROM Emp", "SELECT id / dept AS q FROM Emp"),
        ("SELECT id / dept AS q, COUNT(*) AS n FROM Emp GROUP BY q", whole),
        ("SELECT id / dept AS q FROM Emp UNION ALL SELECT id FROM Dept", whole),
        ("SELECT x.q FROM (SELECT id / dept AS q FROM Emp) x WHERE x.q > 1", whole),
        ("SELECT x.q + 1 AS w FROM (SELECT id / dept AS q FROM Emp) x", whole),
        ("SELECT id, (SELECT AVG(id) FROM Dept) AS v FROM Dept", "SELECT id FROM Dept"),
        ("SELECT id, COALESCE(id / dept, 0) AS q FROM Emp", whole),
        ("SELECT SUM(id / dept) AS s FROM Emp", "SELECT SUM(id) AS s FROM Emp"),
        ("SELECT -(id / dept) AS q FROM Emp", whole),
        ("SELECT e.id FROM Emp e JOIN Dept d ON d.id = e.dept AND e.id / 2 > 1", whole),
        // Written alike on both sides, the page is still read, and its sort by a quotient refused.
        (
            "SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept ORDER BY v DESC LIMIT 1",
            "SELECT dept, AVG(id) AS v FROM Emp WHERE TRUE GROUP BY dept ORDER BY v DESC LIMIT 1",
        ),
    ] {
        refused(a, b, read);
    }
    // A quotient of a DECIMAL of another scale, whose scale MySQL shows it to; a quotient's is 4.
    for a in [
        "SELECT salary / 2 AS q FROM Emp",
        "SELECT 1.5 / dept AS q FROM Emp",
        "SELECT AVG(salary) AS v FROM Emp",
        "SELECT id / dept / 2 AS q FROM Emp",
    ] {
        refused(a, whole, "`/` or `AVG` of a DECIMAL not known to be of scale 0");
    }
    // Of a string or a date MySQL makes a number first.
    for (a, fragment) in [
        ("SELECT name / 2 AS q FROM Emp", "`/` or `AVG` over a value that is not a number"),
        ("SELECT hired DIV 2 AS q FROM Emp", "`DIV` over a value that is not a number"),
        ("SELECT name % 2 AS q FROM Emp", "`%` or `MOD` over a value that is not a number"),
    ] {
        refused(a, whole, fragment);
    }
    // MySQL's `a MOD b`, which the parser does not read.
    assert_eq!(refusal("SELECT id MOD 2 AS r FROM Emp", whole).0, "parse");
}

/// MySQL's `ROUND` in the plan's terms, to a whole number of digits from 0 to 3 written out. What
/// it rounds of a quotient is not what MySQL shows of one: `ROUND(2499 / 20000, 2)` is `0.12`, off
/// the `0.124950000` MySQL keeps, and the same quotient read through a column of a derived table
/// MySQL wrote first is `0.1250`, and rounds to `0.13`. So `ROUND` of a division written in the call
/// is one function of the dividend and the divisor, read wherever a value is, with no quotient in
/// the plan; of an integer it is the integer; of any other exact number a function of it; and of a
/// quotient it reads any other way it is refused. Every query here was run on MySQL 8.4.
#[test]
fn a_round_is_a_function_of_what_is_written_in_it() {
    let whole = "SELECT id FROM Emp";
    // Spellings MySQL computes alike lower to one plan.
    for (my, spelled) in [
        ("SELECT dept, ROUND(AVG(id), 2) AS v FROM Emp GROUP BY dept", "SELECT dept, ROUND(SUM(id) / COUNT(id), 2) AS v FROM Emp GROUP BY dept"),
        (
            "SELECT ROUND(AVG(DISTINCT dept), 1) AS v FROM Emp",
            "SELECT ROUND(SUM(DISTINCT dept) / COUNT(DISTINCT dept), 1) AS v FROM Emp",
        ),
        ("SELECT ROUND(id / dept) AS r FROM Emp", "SELECT ROUND(id / dept, 0) AS r FROM Emp"),
        ("SELECT ROUND((id / dept), 1) AS r FROM Emp", "SELECT ROUND(id / dept, 1) AS r FROM Emp"),
        ("SELECT ROUND (id / dept, 2) AS r FROM Emp", "SELECT round(id / dept, 2) AS r FROM Emp"),
        ("SELECT ROUND(salary) AS r FROM Emp", "SELECT ROUND(salary, 0) AS r FROM Emp"),
        // Of an integer, the integer, whatever the digits.
        ("SELECT ROUND(id) AS r FROM Emp", "SELECT id AS r FROM Emp"),
        ("SELECT ROUND(dept, 2) AS r FROM Emp", "SELECT dept AS r FROM Emp"),
        ("SELECT ROUND(id DIV 2, 1) AS r FROM Emp", "SELECT id DIV 2 AS r FROM Emp"),
        // The rounded value is an exact number: grouped by and made distinct as one.
        ("SELECT DISTINCT ROUND(id / dept, 1) AS r FROM Emp", "SELECT ROUND(id / dept, 1) AS r FROM Emp GROUP BY ROUND(id / dept, 1)"),
        (
            "SELECT ROUND(id / dept, 1) AS r, COUNT(*) AS n FROM Emp GROUP BY r",
            "SELECT ROUND(id / dept, 1) AS r, COUNT(*) AS n FROM Emp GROUP BY ROUND(id / dept, 1)",
        ),
        (
            "SELECT dept, ROUND(AVG(id), 2) AS v FROM Emp GROUP BY dept ORDER BY v DESC LIMIT 1",
            "SELECT dept, ROUND(AVG(id), 2) AS v FROM Emp GROUP BY dept ORDER BY 2 DESC LIMIT 1",
        ),
    ] {
        let plan = mysql(my, spelled).unwrap_or_else(|e| panic!("{my}\n  refused: {e}"));
        assert_eq!(queries(&plan)[0], queries(&plan)[1], "{my}\n  does not lower as\n{spelled}");
    }
    // Each reading is a function of its own name, never PostgreSQL's `ROUND`, and the one over a
    // division holds its operands and no quotient.
    for (q, name) in [
        ("SELECT ROUND(id / dept, 2) AS r FROM Emp", "q_my_round_div_2"),
        ("SELECT ROUND(100 * id / dept, 1) AS r FROM Emp", "q_my_round_div_1"),
        ("SELECT dept, ROUND(AVG(id), 3) AS v FROM Emp GROUP BY dept", "q_my_round_div_3"),
        ("SELECT ROUND(id / dept) AS r FROM Emp", "q_my_round_div_0"),
        ("SELECT ROUND(salary, 1) AS r FROM Emp", "q_my_round_dec_1"),
        ("SELECT ROUND(SUM(salary)) AS r FROM Emp", "q_my_round_dec_0"),
        ("SELECT ROUND(SUM(id), 2) AS r FROM Emp", "q_my_round_dec_2"),
    ] {
        let plan = mysql(q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
        let call = node(&plan, name).unwrap_or_else(|| panic!("{q}: no {name} in {plan}"));
        assert_eq!(call["type"], "REAL", "{q}");
        assert_eq!(call["operand"].as_array().map(Vec::len), Some(if name.contains("_div_") { 2 } else { 1 }), "{q}");
        for other in ["ROUND", "q_my_div", "q_my_round_int"] {
            assert!(node(&plan, other).is_none(), "{q}: {other} in {plan}");
        }
    }
    // The mark on an integer's `ROUND` does not reach the provers.
    let plan = mysql("SELECT ROUND(id) AS r FROM Emp GROUP BY ROUND(id)", "SELECT ROUND(COUNT(*), 2) AS r FROM Emp").unwrap();
    assert!(!plan.to_string().contains("q_my_round"), "{plan}");
    // Read wherever a value is: compared, with a constant and with a column of its scale, sorted
    // by, aggregated, in a set operation and a subquery, passed on and read again.
    for (a, b) in [
        ("SELECT id FROM Emp WHERE ROUND(id / dept, 2) > 0.5", "SELECT id FROM Emp WHERE 0.5 < ROUND(id / dept, 2)"),
        (
            "SELECT dept FROM Emp GROUP BY dept HAVING ROUND(AVG(id), 1) > 1",
            "SELECT dept FROM Emp GROUP BY dept HAVING ROUND(SUM(id) / COUNT(id), 1) > 1",
        ),
        ("SELECT id FROM Emp WHERE ROUND(id / dept, 2) = salary", "SELECT id FROM Emp WHERE salary = ROUND(id / dept, 2)"),
        ("SELECT id FROM Emp WHERE ROUND(id / dept) = dept", "SELECT id FROM Emp WHERE dept = ROUND(id / dept)"),
        ("SELECT id FROM Emp ORDER BY ROUND(id / dept, 2), id LIMIT 3", "SELECT id FROM Emp ORDER BY ROUND(id / dept, 2), id LIMIT 3"),
        ("SELECT SUM(ROUND(id / dept, 2)) AS s FROM Emp", "SELECT SUM(ROUND(id / dept, 2)) AS s FROM Emp WHERE TRUE"),
        ("SELECT id, COALESCE(ROUND(id / dept, 2), 0) AS q FROM Emp", "SELECT id, IFNULL(ROUND(id / dept, 2), 0) AS q FROM Emp"),
        ("SELECT -ROUND(id / dept, 2) AS q FROM Emp", "SELECT -ROUND(id / dept, 2) AS q FROM Emp WHERE TRUE"),
        (
            "SELECT ROUND(id / dept, 2) AS r FROM Emp UNION ALL SELECT ROUND(id / 2, 2) FROM Dept",
            "SELECT ROUND(id / 2, 2) AS r FROM Dept UNION ALL SELECT ROUND(id / dept, 2) FROM Emp",
        ),
        (
            "SELECT e.id FROM Emp e WHERE ROUND(e.id / e.dept, 2) IN (SELECT ROUND(d.id / 3, 2) FROM Dept d)",
            "SELECT e.id FROM Emp e WHERE EXISTS (SELECT 1 FROM Dept d WHERE ROUND(d.id / 3, 2) = ROUND(e.id / e.dept, 2))",
        ),
        ("SELECT id, (SELECT ROUND(AVG(id), 2) FROM Dept) AS v FROM Dept", "SELECT id, (SELECT ROUND(AVG(id), 2) FROM Dept) AS v FROM Dept"),
        (
            "SELECT x.r FROM (SELECT ROUND(id / dept, 2) AS r FROM Emp) x WHERE x.r > 1",
            "SELECT ROUND(id / dept, 2) AS r FROM Emp WHERE ROUND(id / dept, 2) > 1",
        ),
        ("SELECT x.r + 1 AS w FROM (SELECT ROUND(id / dept, 2) AS r FROM Emp) x", "SELECT ROUND(id / dept, 2) + 1 AS w FROM Emp"),
        (
            "SELECT e.id FROM Emp e JOIN Dept d ON d.id = e.dept AND ROUND(e.id / 2, 1) > 1",
            "SELECT e.id FROM Emp e JOIN Dept d ON d.id = e.dept WHERE ROUND(e.id / 2, 1) > 1",
        ),
        // A division of two exact columns of a derived table, and of a rounded quotient.
        (
            "SELECT ROUND(x.s / x.n, 2) AS r FROM (SELECT dept, SUM(id) AS s, COUNT(*) AS n FROM Emp GROUP BY dept) x",
            "SELECT ROUND(SUM(id) / COUNT(*), 2) AS r FROM Emp GROUP BY dept",
        ),
        ("SELECT ROUND(ROUND(id / dept) / 3, 2) AS r FROM Emp", "SELECT ROUND(ROUND(id / dept, 0) / 3, 2) AS r FROM Emp"),
        // Of a DECIMAL: exact, and at the column's scale where it names more digits.
        ("SELECT id FROM Emp WHERE ROUND(salary, 1) > 2.5", "SELECT id FROM Emp WHERE 2.5 < ROUND(salary, 1)"),
        ("SELECT id FROM Emp WHERE ROUND(salary, 3) = salary", "SELECT id FROM Emp WHERE salary = ROUND(salary, 3)"),
        // Beside an `ORDER BY` of the quotient MySQL reads and the plan drops.
        ("SELECT ROUND(id / dept, 2) AS r FROM Emp ORDER BY id / dept", "SELECT ROUND(id / dept, 2) AS r FROM Emp"),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // A quotient `ROUND` does not hold as written: read through a column, by an alias, or under
    // another operation, where MySQL may round what it stored.
    for a in [
        "SELECT ROUND(x.q, 2) AS r FROM (SELECT id / dept AS q FROM Emp) x",
        "SELECT ROUND(x.v, 2) AS r FROM (SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept) x",
        "SELECT dept, AVG(id) AS v FROM Emp GROUP BY dept HAVING ROUND(v, 1) > 1",
        "SELECT ROUND(-(id / dept), 2) AS r FROM Emp",
        "SELECT ROUND(COALESCE(id / dept, 0), 2) AS r FROM Emp",
    ] {
        refused(a, whole, "a quotient of `/` or `AVG` read");
    }
    // The digits: a whole number from 0 to 3, written out. Past 3 MySQL returns a quotient as it
    // shows it, and any other count it rounds, converts or reads from a row.
    for digits in ["4", "30", "-1", "1 + 1", "'2'", "2.0", "NULL", "dept", "(2)", "02"] {
        refused(&format!("SELECT ROUND(id / dept, {digits}) AS r FROM Emp"), whole, &format!("ROUND to {digits} digits"));
        refused(&format!("SELECT ROUND(salary, {digits}) AS r FROM Emp"), whole, &format!("ROUND to {digits} digits"));
    }
    for (a, fragment) in [
        ("SELECT ROUND() AS r FROM Emp", "ROUND over 0 argument(s)"),
        ("SELECT ROUND(id, 1, 2) AS r FROM Emp", "ROUND over 3 argument(s)"),
        ("SELECT ROUND(DISTINCT id) AS r FROM Emp", "ROUND over 1 argument(s) with DISTINCT"),
        ("SELECT `ROUND`(id) AS r FROM Emp", "the function `ROUND`"),
        // A dividend or a divisor that is a DECIMAL of another scale, or a quotient.
        ("SELECT ROUND(salary / 2, 2) AS r FROM Emp", "ROUND of a quotient whose dividend or divisor is a DECIMAL"),
        ("SELECT ROUND(id / 2.5, 2) AS r FROM Emp", "ROUND of a quotient whose dividend or divisor is a DECIMAL"),
        ("SELECT ROUND(AVG(salary), 2) AS r FROM Emp", "ROUND of a quotient whose dividend or divisor is a DECIMAL"),
        ("SELECT ROUND(id / dept / 2, 2) AS r FROM Emp", "ROUND of a quotient whose dividend or divisor is a DECIMAL"),
        // A product over the quotient is a product of decimals.
        ("SELECT ROUND(id / dept * 100, 2) AS r FROM Emp", "`*` over anything but two integers"),
        // Of a string or a date MySQL makes a number first.
        ("SELECT ROUND(name, 1) AS r FROM Emp", "ROUND over a value that is not a number"),
        ("SELECT ROUND(hired) AS r FROM Emp", "ROUND over a value that is not a number"),
        ("SELECT ROUND(name / 2, 1) AS r FROM Emp", "ROUND of a quotient over a value that is not a number"),
        // The rounded number is of its own scale: compared with a column of another, MySQL may cut
        // one of the two.
        ("SELECT id FROM Emp WHERE ROUND(salary, 1) = salary", "not known to be of one scale"),
        ("SELECT id FROM Emp WHERE ROUND(id / dept, 1) = salary", "not known to be of one scale"),
        // MySQL matches a key as it is written: `ROUND(id)` is not the column, and a division under
        // `ROUND` is not the key that is the division (1055 for both). `ROUND(id, 0)` MySQL takes
        // for the key `ROUND(id)`, which it writes so itself; the lowering compares the two as
        // they are spelled, and refuses.
        ("SELECT name FROM Emp GROUP BY ROUND(id)", "not functionally dependent on GROUP BY"),
        ("SELECT ROUND(id / dept, 2) AS r, COUNT(*) AS n FROM Emp GROUP BY id / dept", "not functionally dependent on GROUP BY"),
        ("SELECT ROUND(id, 0) AS r FROM Emp GROUP BY ROUND(id)", "not functionally dependent on GROUP BY"),
        // A derived table on the NULL side of an outer join selects columns and no call.
        (
            "SELECT e.id FROM Emp e LEFT JOIN (SELECT id, ROUND(id / 2, 1) AS h FROM Dept) d ON d.id = e.dept WHERE d.h IS NULL",
            "on the side of an outer join that may be NULL",
        ),
    ] {
        refused(a, whole, fragment);
    }
}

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
        ("SELECT id FROM d WHERE a > 5 OR b < 5", "SELECT id FROM d WHERE b < 5 OR a > 5"),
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

/// MySQL looks a name up in an order of its own. One that two tables of a query have, without its
/// table, it rejects in `WHERE` and reads off the select list in `GROUP BY`, `HAVING` and `ORDER BY`.
/// One in `HAVING` it looks for among the select items, the `GROUP BY` keys and the queries around,
/// and never among the columns of the query's own tables. The lowering reads a name as PostgreSQL
/// does, off the nearest table that has it, so a name is read only where both find the same column.
#[test]
fn a_name_is_read_where_mysql_finds_the_column_the_plan_reads() {
    let whole = "SELECT id FROM Emp";
    // Emp and Dept both have an id and a name.
    let both = "without its table";
    for (a, b) in [
        ("SELECT e.id FROM Emp e JOIN Dept d ON d.id = e.dept WHERE name = 'x'", whole),
        ("SELECT d.name FROM Emp e JOIN Dept d ON d.id = e.dept GROUP BY e.id, d.name HAVING name = 'x'", whole),
        ("SELECT d.name, COUNT(*) AS c FROM Emp e JOIN Dept d ON d.id = e.dept GROUP BY d.id, name", whole),
        ("SELECT d.name FROM Emp e JOIN Dept d ON d.id = e.dept ORDER BY id LIMIT 1", whole),
        ("SELECT e.id FROM Emp e JOIN Dept d ON d.id = id", whole),
        // Two tables of the queries around have it, and the subquery's own has not.
        ("SELECT e.id FROM Emp e JOIN Emp g ON g.id = e.id WHERE EXISTS (SELECT 1 FROM Dept d WHERE d.id = dept)", whole),
    ] {
        refused(a, b, both);
    }
    refused("SELECT x.id FROM (SELECT id, id FROM Emp) x", whole, "derived table with two columns named id");
    for (a, b) in [
        ("SELECT e.id, hired FROM Emp e JOIN Dept d ON d.id = e.dept WHERE salary > 1 AND dept = 2", whole),
        ("SELECT id FROM Emp WHERE EXISTS (SELECT 1 FROM Dept WHERE Dept.id = dept)", whole),
        // The subquery's own table has the name, and that is the one both read.
        ("SELECT id FROM Emp WHERE EXISTS (SELECT 1 FROM Dept WHERE id = dept)", whole),
        ("SELECT e.id FROM Emp e JOIN Emp g ON g.id = e.id WHERE EXISTS (SELECT 1 FROM Dept d WHERE d.id = e.dept)", whole),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }

    let having = "HAVING names the column";
    for (a, b) in [
        // A column the key determines, in no list: to MySQL the query around's, or an error.
        ("SELECT id FROM Emp WHERE dept IN (SELECT d.id FROM Dept d GROUP BY d.id HAVING name = 'x')", whole),
        ("SELECT id FROM Emp e WHERE EXISTS (SELECT f.dept FROM Emp f GROUP BY f.id HAVING f.salary > 0)", whole),
        ("SELECT id FROM Emp WHERE EXISTS (SELECT Emp.dept FROM Emp GROUP BY Emp.id HAVING Emp.salary > 0)", whole),
        ("SELECT dept FROM Emp GROUP BY id HAVING salary > 0", "SELECT dept FROM Emp WHERE salary > 0 GROUP BY id"),
        ("SELECT COUNT(*) AS c FROM Emp HAVING salary > 0", "SELECT COUNT(*) AS c FROM Emp WHERE salary > 0"),
        ("SELECT dept FROM Emp GROUP BY dept HAVING MAX(salary) > 0 AND salary > 0", "SELECT dept FROM Emp GROUP BY dept"),
        // The select item of that name is another column than the one the tables give.
        (
            "SELECT id FROM Emp e WHERE EXISTS (SELECT e.name FROM Dept d GROUP BY d.id, d.name HAVING name = 'x')",
            whole,
        ),
        // From a subquery of HAVING, too, where the subquery's own tables do not have the name, or
        // where what it reads is not a table the catalog declares.
        ("SELECT dept FROM Emp GROUP BY dept HAVING EXISTS (SELECT 1 FROM Dept d WHERE d.id = salary)", whole),
        (
            "SELECT dept FROM Emp GROUP BY dept HAVING COUNT(*) > (SELECT COUNT(*) FROM (SELECT id FROM Emp) x WHERE salary > 100)",
            "SELECT dept FROM Emp GROUP BY dept",
        ),
    ] {
        refused(a, b, having);
    }
    let grouped = "SELECT dept FROM Emp GROUP BY dept";
    for (a, b) in [
        // A name a table of the subquery's own has is the subquery's, to MySQL as to the plan.
        ("SELECT dept FROM Emp GROUP BY dept HAVING COUNT(*) > (SELECT COUNT(*) FROM Emp WHERE salary > 100)", grouped),
        ("SELECT dept FROM Emp GROUP BY dept HAVING COUNT(*) > (SELECT COUNT(*) FROM Emp f WHERE f.salary > 100)", grouped),
        ("SELECT dept, COUNT(*) AS c FROM Emp GROUP BY dept HAVING dept > 1 AND COUNT(*) > 1", "SELECT dept, COUNT(*) AS c FROM Emp GROUP BY dept"),
        ("SELECT e.dept FROM Emp e GROUP BY e.dept HAVING dept > 1", grouped),
        ("SELECT dept FROM Emp GROUP BY dept HAVING Emp.dept > 1", grouped),
        // A select item is where MySQL finds a column its key determines.
        ("SELECT id, salary FROM Emp GROUP BY id HAVING salary > 0", "SELECT id, salary FROM Emp WHERE salary > 0"),
        // Inside an aggregate a name is read off the tables by both.
        ("SELECT dept FROM Emp GROUP BY dept HAVING SUM(salary) > 10 AND MAX(id) > 1", grouped),
        ("SELECT dept FROM Emp GROUP BY dept HAVING COUNT(*) > (SELECT COUNT(*) FROM Dept d WHERE d.id > 1)", grouped),
        ("SELECT dept FROM Emp GROUP BY dept HAVING COUNT(*) >= (SELECT COUNT(*) FROM Emp f WHERE f.dept = dept)", grouped),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }

    // A GROUP BY key that is a select alias, where no table of the query has the name and a query
    // around has: MySQL, as PostgreSQL, groups by the select item.
    refused(
        "SELECT id FROM Emp WHERE EXISTS (SELECT d.id AS salary FROM Dept d GROUP BY salary HAVING COUNT(*) > 1)",
        whole,
        "a select alias and a column of a query around",
    );
    for (a, b) in [
        ("SELECT d.id AS k FROM Dept d GROUP BY k", "SELECT d.id AS k FROM Dept d"),
        // Where the query's own table has the name, the column is the key to both.
        ("SELECT id FROM Emp WHERE EXISTS (SELECT d.id AS name FROM Dept d GROUP BY name, d.id)", whole),
    ] {
        mysql(a, b).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// MySQL 8.4 reads a grouped query by rules of its own, and the lowering follows them: a whole
/// number written out as a `GROUP BY` key is a position in the select list, in parentheses too; a
/// column is grouped where the keys determine it, through a key of its table that is `NOT NULL` or
/// an equality among the conjuncts of `WHERE` or of an inner `ON`; a bare name of `HAVING` is the
/// select item that goes by it, unless a key that is a column has it; and an `ORDER BY` with no
/// `LIMIT`, which is no part of the plan (what it does to the order of the rows is the plan's
/// `order`, issue #474), is read as MySQL reads it first. A key that is an expression is
/// matched with a whole select item or `ORDER BY` key alone. Each reading below, and each refusal,
/// was run on MySQL 8.4, which rejects each refused query but the five said to be its.
#[test]
fn a_grouped_query_is_read_as_mysql_reads_it() {
    for (a, b) in [
        ("SELECT dept, COUNT(*) AS n FROM Emp GROUP BY 1", "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept"),
        ("SELECT dept, COUNT(*) AS n FROM Emp GROUP BY (1)", "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept"),
        ("SELECT dept, name, COUNT(*) AS n FROM Emp GROUP BY 1, ((2))", "SELECT dept, name, COUNT(*) AS n FROM Emp GROUP BY dept, name"),
        // A select alias in HAVING is the item; a GROUP BY key may be the alias too.
        ("SELECT dept + 1 AS d, COUNT(*) AS n FROM Emp GROUP BY d HAVING d > 2", "SELECT dept + 1 AS d, COUNT(*) AS n FROM Emp GROUP BY dept + 1 HAVING d > 2"),
        // An alias over a column of the table of that name: the item, `id`.
        ("SELECT id AS dept, COUNT(*) AS n FROM Emp GROUP BY id HAVING dept > 2", "SELECT id AS dept, COUNT(*) AS n FROM Emp GROUP BY id HAVING id > 2"),
        // A GROUP BY key that is the column of that name: the column, `Emp.dept`.
        ("SELECT id AS dept, COUNT(*) AS n FROM Emp GROUP BY dept, id HAVING dept > 2", "SELECT id AS dept, COUNT(*) AS n FROM Emp GROUP BY dept, id HAVING Emp.dept > 2"),
        // An ORDER BY with no LIMIT whose keys MySQL takes is no part of the plan.
        ("SELECT dept FROM Emp GROUP BY dept ORDER BY COUNT(*) DESC", "SELECT dept FROM Emp GROUP BY dept"),
        ("SELECT COUNT(*) AS n FROM Emp GROUP BY dept ORDER BY dept", "SELECT COUNT(*) AS n FROM Emp GROUP BY dept"),
        ("SELECT id FROM Emp GROUP BY id ORDER BY name", "SELECT id FROM Emp GROUP BY id"),
        ("SELECT DISTINCT dept FROM Emp ORDER BY dept + 1", "SELECT DISTINCT dept FROM Emp"),
        ("SELECT dept FROM Emp ORDER BY name", "SELECT dept FROM Emp"),
        // A number that is no position is a constant to MySQL, in ORDER BY as in GROUP BY.
        ("SELECT dept FROM Emp ORDER BY 1.5", "SELECT dept FROM Emp"),
        ("SELECT dept FROM Emp ORDER BY 18446744073709551616", "SELECT dept FROM Emp"),
        // A key that is an expression is matched with a whole select item, parentheses aside.
        ("SELECT ((dept + 1)) AS d FROM Emp GROUP BY dept + 1", "SELECT dept + 1 AS d FROM Emp GROUP BY (dept + 1)"),
        // An ORDER BY key is the select item it is written as, a column named alone the item's
        // column of that name, though two tables have one.
        (
            "SELECT e.dept AS g, COUNT(e.id) AS c FROM Emp e LEFT JOIN Emp f ON e.id = f.id GROUP BY e.dept ORDER BY COUNT(id) DESC",
            "SELECT e.dept AS g, COUNT(e.id) AS c FROM Emp e LEFT JOIN Emp f ON e.id = f.id GROUP BY e.dept",
        ),
        (
            "SELECT DISTINCT e.id + 1 AS k FROM Emp e JOIN Emp f ON e.dept = f.dept ORDER BY id + 1",
            "SELECT DISTINCT e.id + 1 AS k FROM Emp e JOIN Emp f ON e.dept = f.dept",
        ),
        // An item that holds a query is the key a GROUP BY names it as, by its position or alias.
        (
            "SELECT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m, COUNT(*) AS n FROM Emp GROUP BY 1",
            "SELECT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m, COUNT(*) AS n FROM Emp GROUP BY m",
        ),
    ] {
        let one = mysql(a, a).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
        let other = mysql(b, b).unwrap_or_else(|e| panic!("{b}\n  refused: {e}"));
        assert_eq!(queries(&one)[0], queries(&other)[0], "{a}\n{b}");
    }
    for a in [
        "SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept HAVING n > 1",
        // Determined by the table's key, or through an equality and the other table's key.
        "SELECT id, name, salary FROM Emp GROUP BY id",
        "SELECT e.dept, d.name FROM Emp e JOIN Dept d ON d.id = e.dept GROUP BY e.dept",
        "SELECT e.dept, d.name FROM Emp e, Dept d WHERE d.id = e.dept GROUP BY e.dept",
        "SELECT e.dept, e.name FROM Emp e WHERE e.dept = e.id GROUP BY e.dept",
        "SELECT dept, name FROM Emp WHERE id = 3 GROUP BY dept",
        // A part of an item that is a key is read through the columns the keys are; a whole
        // ORDER BY key is matched with a key.
        "SELECT (dept + 1) * 2 AS d FROM Emp GROUP BY dept + 1, dept",
        "SELECT COUNT(*) AS n FROM Emp GROUP BY dept + 1 ORDER BY dept + 1",
        "SELECT dept FROM Emp ORDER BY 1.5 LIMIT 2",
        "SELECT COUNT(*) AS n FROM Emp GROUP BY 18446744073709551616",
        // The key `t` is another alias of the item `dept`, and HAVING names `n`.
        "SELECT dept AS t, COUNT(*) AS n FROM Emp GROUP BY t HAVING n > 0",
        // An item that holds a query, as its own key; an ORDER BY key that holds one, read through
        // the columns it reads, which the select list holds; a chain of AND, however grouped.
        "SELECT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m, COUNT(*) AS n FROM Emp GROUP BY m HAVING m > 0",
        "SELECT EXISTS (SELECT 1 FROM Dept d WHERE d.id = Emp.dept) AS m FROM Emp GROUP BY 1",
        "SELECT DISTINCT dept, (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m FROM Emp ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept)",
        "SELECT (dept > 1 AND salary > 1) AND id > 1 AS x FROM Emp GROUP BY dept > 1 AND (salary > 1 AND id > 1)",
        "SELECT (dept > 1 AND salary > 1) AND id > 1 AS x, COUNT(*) AS n FROM Emp GROUP BY 1 ORDER BY dept > 1 AND (salary > 1 AND id > 1)",
    ] {
        mysql(a, a).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    let whole = "SELECT id FROM Emp";
    for (a, fragment) in [
        // A dependence the lowering does not read: MySQL reads the first, the `ON` of an outer join
        // that is the equality alone, and none of the rest (an equality under OR or of an
        // expression; `-1` is a constant to it).
        ("SELECT e.dept, d.name FROM Emp e LEFT JOIN Dept d ON d.id = e.dept GROUP BY e.dept", "not functionally dependent"),
        ("SELECT e.dept, e.name FROM Emp e WHERE e.dept = e.id OR e.id = 0 GROUP BY e.dept", "not functionally dependent"),
        ("SELECT e.dept, e.name FROM Emp e WHERE e.dept = e.id + 0 GROUP BY e.dept", "not functionally dependent"),
        ("SELECT dept FROM Emp GROUP BY -1", "not functionally dependent"),
        // A position at or after a `*`, which MySQL counts in the columns it expands to.
        ("SELECT Emp.*, COUNT(*) AS n FROM Emp GROUP BY 1", "at or after a * of the select list"),
        // A position of 2^32 or more, which MySQL reads modulo 2^32: the first is `GROUP BY 1`.
        ("SELECT dept, COUNT(*) AS n FROM Emp GROUP BY 4294967297", "of 32 bits or more"),
        ("SELECT dept, name FROM Emp ORDER BY 4294967298 DESC LIMIT 1", "of 32 bits or more"),
        // Two select items that answer to a name (ERROR 1052).
        ("SELECT name AS dept, dept FROM Emp GROUP BY dept", "which two select items answer to"),
        ("SELECT id AS x, dept AS x, COUNT(*) AS n FROM Emp GROUP BY id, dept HAVING x > 0", "a select alias that two select items answer"),
        // An alias in HAVING inside an aggregate or a subquery, which MySQL reads, where no table has
        // the name, by rules not followed here.
        ("SELECT dept AS d, COUNT(*) AS n FROM Emp GROUP BY dept HAVING SUM(d) > 0", "inside an aggregate or a subquery"),
        ("SELECT dept AS d, COUNT(*) AS n FROM Emp GROUP BY dept HAVING EXISTS (SELECT 1 FROM Dept WHERE Dept.id = d)", "inside an aggregate or a subquery"),
        // An alias in HAVING where the GROUP BY key is another alias of an item that is the
        // column of that name: MySQL runs it, reading the column `Emp.dept`.
        ("SELECT dept AS d, COUNT(*) AS dept FROM Emp GROUP BY d HAVING dept > 1", "by another alias of its item"),
        // A key that is an expression, matched with a part of an item or of an ORDER BY key
        // (ERROR 1055), an alias of the key's item among them.
        ("SELECT (dept + 1) * 2 AS d FROM Emp GROUP BY dept + 1", "not functionally dependent"),
        ("SELECT COALESCE(dept + 1, 0) AS d FROM Emp GROUP BY dept + 1", "not functionally dependent"),
        ("SELECT dept + 1 AS k, (dept + 1) * 2 AS d FROM Emp GROUP BY k", "not functionally dependent"),
        ("SELECT COUNT(*) AS n FROM Emp GROUP BY dept + 1 ORDER BY (dept + 1) * 2", "an ORDER BY key of a grouped select"),
        // An ORDER BY key of a plain select with no LIMIT that MySQL rejects otherwise than as a
        // name no table has: a name two tables have (ERROR 1052), a subquery it rejects (1055), an
        // aggregate (3029).
        ("SELECT e.id FROM Emp e JOIN Emp f ON e.id = f.id ORDER BY name", "an ORDER BY key, which MySQL reads"),
        ("SELECT id FROM Emp ORDER BY (SELECT f.name FROM Emp f GROUP BY f.dept LIMIT 1)", "an ORDER BY key, which MySQL reads"),
        ("SELECT 1 AS one FROM Emp ORDER BY COUNT(*)", "an ORDER BY key, which MySQL reads"),
        // The key written out in HAVING, beside GROUP BY of its position or of itself (ERROR 1054).
        ("SELECT dept + 1 AS d, COUNT(*) AS n FROM Emp GROUP BY 1 HAVING dept + 1 > 2", "HAVING names the column dept"),
        ("SELECT dept + 1 AS d, COUNT(*) AS n FROM Emp GROUP BY dept + 1 HAVING dept + 1 > 2", "HAVING names the column dept"),
        // ORDER BY keys MySQL rejects with no LIMIT too (ERROR 1055, 3065, 1250).
        ("SELECT dept, COUNT(*) AS n FROM Emp GROUP BY dept ORDER BY name", "an ORDER BY key of a grouped select"),
        ("SELECT DISTINCT dept FROM Emp ORDER BY name", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT DISTINCT id FROM Emp ORDER BY name", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT DISTINCT dept FROM Emp GROUP BY dept, name ORDER BY name", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT x.dept FROM (SELECT DISTINCT dept FROM Emp ORDER BY name) x", "an ORDER BY key of a SELECT DISTINCT"),
        // A key spelled as a select item, of another table's column of that name.
        ("SELECT DISTINCT e.id FROM Emp e JOIN Emp f ON e.dept = f.dept ORDER BY f.id", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT e.name FROM Emp e JOIN Emp f ON e.dept = f.dept GROUP BY e.name ORDER BY f.name", "an ORDER BY key of a grouped select"),
        // Written as no select item, the key's name two tables have (ERROR 1052).
        ("SELECT e.dept AS g, COUNT(e.id) AS c FROM Emp e LEFT JOIN Emp f ON e.id = f.id GROUP BY e.dept ORDER BY MAX(id) DESC", "without its table"),
        ("SELECT dept FROM Emp UNION SELECT id FROM Dept ORDER BY Emp.dept", "not an output column of a set operation"),
        // An expression that holds a query, which MySQL matches with nothing written alike
        // (ERROR 1055, 3065): a subquery as the key and as the item, `IN (SELECT …)` so, a second
        // item written as the first, and an ORDER BY key written as a key or an item, with a LIMIT
        // and without one.
        ("SELECT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m FROM Emp GROUP BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept)", "post-aggregate expression"),
        ("SELECT dept IN (SELECT id FROM Dept) AS m FROM Emp GROUP BY dept IN (SELECT id FROM Dept)", "post-aggregate expression"),
        ("SELECT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m, (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m2 FROM Emp GROUP BY m", "post-aggregate expression"),
        ("SELECT COUNT(*) AS n FROM Emp GROUP BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept)", "an ORDER BY key of a grouped select"),
        ("SELECT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m, COUNT(*) AS n FROM Emp GROUP BY m ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) DESC LIMIT 2", "an ORDER BY key of a grouped select"),
        ("SELECT DISTINCT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m FROM Emp ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept)", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT DISTINCT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m FROM Emp ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) LIMIT 2", "which no select item is written as"),
        // Written as an item but grouped otherwise: MySQL tells `a - (b - c)` from `a - b - c`, as
        // it does not `(a AND b) AND c` from `a AND (b AND c)`.
        ("SELECT DISTINCT dept - (salary - id) AS x FROM Emp ORDER BY dept - salary - id", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT DISTINCT dept + (salary + id) AS x FROM Emp ORDER BY dept + salary + id", "an ORDER BY key of a SELECT DISTINCT"),
        ("SELECT dept - (salary - id) AS x, COUNT(*) AS n FROM Emp GROUP BY 1 ORDER BY dept - salary - id", "an ORDER BY key of a grouped select"),
        // A simple CASE and a searched one of one list of arguments, which MySQL takes for one
        // another though their values differ where `dept` is not `id`: on the reference server two
        // such GROUP BY keys are one group, a second key is read as the item `x`, an ORDER BY key
        // sorts by the item, two ORDER BY keys and two items of a SELECT DISTINCT are merged.
        ("SELECT COUNT(*) AS n FROM Emp GROUP BY CASE WHEN id THEN 7 ELSE dept END, CASE dept WHEN id THEN 7 END", "in one select"),
        ("SELECT CASE WHEN id THEN 7 ELSE dept END AS x, COUNT(*) AS n FROM Emp GROUP BY x, CASE dept WHEN id THEN 7 END", "in one select"),
        ("SELECT CASE dept WHEN id THEN 7 ELSE 8 END AS x, COUNT(*) AS n FROM Emp GROUP BY CASE WHEN id THEN 7 WHEN dept THEN 8 END", "in one select"),
        ("SELECT id, CASE dept WHEN id THEN 7 END AS x FROM Emp ORDER BY CASE WHEN id THEN 7 ELSE dept END, id LIMIT 3", "in one select"),
        ("SELECT id FROM Emp ORDER BY CASE WHEN id THEN 7 ELSE dept END, CASE dept WHEN id THEN 7 END DESC, id DESC LIMIT 2", "in one select"),
        ("SELECT DISTINCT CASE WHEN id THEN 7 ELSE dept END AS x, CASE dept WHEN id THEN 7 END AS y FROM Emp", "in one select"),
        // An ORDER BY key with a slice, written as an item that reads a column of a query around:
        // MySQL sorts by the item, `o.dept + e.id`, where the key alone is `e.dept + e.id`.
        ("SELECT o.id, (SELECT o.dept + e.id FROM Emp e ORDER BY dept + id DESC LIMIT 1) AS m FROM Emp AS o", "which MySQL may read as a select item"),
    ] {
        refused(a, whole, fragment);
    }
    // Of one form, or not alike, the two are read as written; and a key that names its column by a
    // table is no item of another table's column of that name.
    for a in [
        "SELECT d.id, COUNT(*) AS n FROM Emp e JOIN Dept d ON d.id = e.id GROUP BY e.id",
        "SELECT CASE WHEN id THEN 7 ELSE dept END AS x, COUNT(*) AS n FROM Emp GROUP BY CASE WHEN id THEN 7 ELSE dept END",
        "SELECT id, CASE dept WHEN 1 THEN 7 END AS x FROM Emp ORDER BY CASE WHEN id > 1 THEN 7 END, id LIMIT 2",
    ] {
        mysql(a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // Neither is a page both sides take alike read in their place.
    refused(
        "SELECT id, CASE dept WHEN id THEN 7 END AS x FROM Emp ORDER BY CASE WHEN id THEN 7 ELSE dept END, id LIMIT 3",
        "SELECT id, CASE dept WHEN id THEN 7 END AS x FROM Emp WHERE 1 = 1 ORDER BY CASE WHEN id THEN 7 ELSE dept END, id LIMIT 3",
        "in one select",
    );
    // A position in parentheses is a position, past the select list ERROR 1054, and so is it to the
    // page both sides take alike, which is not the item `(2)` written as it.
    let (a, b) = ("SELECT (2) AS k FROM Emp ORDER BY (2) LIMIT 1", "SELECT (2) AS k FROM Emp WHERE 1 = 1 ORDER BY (2) LIMIT 1");
    let (kind, why) = refusal_of(mysql(a, b), a);
    assert_eq!(kind, "schema", "{a}: {why}");
    assert!(why.contains("ORDER BY position 2 out of range"), "{a}\n  refused for: {why}");
    // Nor does a page both sides take alike stand in for such a key: the ORDER BY is read.
    refused(
        "SELECT DISTINCT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m FROM Emp ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) LIMIT 2",
        "SELECT DISTINCT (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) AS m FROM Emp WHERE 1 = 1 ORDER BY (SELECT MAX(f.id) FROM Emp f WHERE f.dept = Emp.dept) LIMIT 2",
        "which no select item is written as",
    );
    for (a, fragment) in [
        ("SELECT dept, COUNT(*) AS n FROM Emp GROUP BY 3", "GROUP BY position 3 is not in the select list"),
        ("SELECT COUNT(*) AS n, dept FROM Emp GROUP BY 1", "of an item with an aggregate in it"),
        ("SELECT dept FROM Emp ORDER BY nosuch", "nosuch"),
    ] {
        let (kind, why) = refusal(a, whole);
        assert_eq!(kind, "schema", "{a}: {why}");
        assert!(why.contains(fragment), "{a}\n  refused for: {why}\n  expected to say: {fragment}");
    }
}

/// Where MySQL reads a column off a key it converts the constant the column is compared with to
/// the column's type first, and several of its paths keep what the conversion rounded or cut:
/// `MAX(n)` under `n BETWEEN 1.5 AND 2.5` over a key on `n` is NULL where a row has 2. A constant
/// is compared with a column only where every such column of the pair holds it as written.
#[test]
fn a_constant_is_compared_with_a_column_that_holds_it() {
    let ddl = "CREATE TABLE k (id INT PRIMARY KEY, n INT, s VARCHAR(5), p DECIMAL(5,2), x DATETIME, KEY (n), KEY (s));";
    // What every integer column of a pair holds is what its narrowest does.
    let tiny = "CREATE TABLE k (id INT PRIMARY KEY, t TINYINT, KEY (t));";
    let whole = "SELECT id FROM k";
    let held = "holds as written";
    for a in [
        "SELECT MAX(n) AS m FROM k WHERE n BETWEEN 1.5 AND 2.5",
        "SELECT id FROM k WHERE n = 1.5",
        "SELECT id FROM k WHERE n IN (1, 2.5)",
        "SELECT id FROM k WHERE 2.5 > n",
        // Ten digits: more than every INT holds.
        "SELECT id FROM k WHERE n > 9999999999",
        "SELECT id FROM k WHERE 9999999999 IN (SELECT n FROM k)",
        "SELECT id FROM k WHERE s = 'abcdefgh'",
        "SELECT id FROM k WHERE s IN ('a', 'abcdef')",
        "SELECT id FROM k WHERE s < 'abcdefgh'",
        "SELECT id FROM k WHERE s LIKE 'abcdef%'",
        "SELECT id FROM k WHERE p = 1.005",
        "SELECT id FROM k WHERE p > 1000",
        "SELECT id FROM k WHERE x = TIMESTAMP '2020-01-01 00:00:00.5'",
        "SELECT id FROM k WHERE x >= TIMESTAMP '2020-01-01 00:00:00.000'",
        // A constant the query computes, and one MySQL puts in the place of a subquery.
        "SELECT id FROM k WHERE n = 1 + 0.5",
        "SELECT id FROM k WHERE n = COALESCE(NULL, 2.5)",
        "SELECT id FROM k WHERE n = CASE WHEN 1 = 1 THEN 2.5 ELSE 0 END",
        "SELECT id FROM k WHERE n = (SELECT 2.5)",
        "SELECT id FROM k WHERE (SELECT n) = 2.5",
        // The column of a derived table, and a key of a grouped query, may be the table's.
        "SELECT z.id FROM (SELECT id, n FROM k) z WHERE z.n = 2.5",
        "SELECT n FROM k GROUP BY n HAVING n > 2.5",
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(held), "{a}\n  refused for: {why}");
    }
    // What MySQL puts in the place of any other subquery over no table is not followed.
    for a in [
        "SELECT id FROM k WHERE n = (SELECT 2 LIMIT 1)",
        "SELECT id FROM k WHERE n = (SELECT 2 UNION SELECT 2)",
        "SELECT id FROM k WHERE n + (SELECT 2 LIMIT 1) = 3",
        "SELECT id FROM k WHERE (SELECT 2 LIMIT 1) IN (SELECT n FROM k)",
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("a subquery that reads no table"), "{a}\n  refused for: {why}");
    }
    for a in [
        "SELECT MAX(n) AS m FROM k WHERE n BETWEEN 1 AND 3",
        "SELECT id FROM k WHERE n = 999999999 OR n IN (1, 2) OR n = -5",
        "SELECT id FROM k WHERE 999999999 IN (SELECT n FROM k)",
        "SELECT id FROM k WHERE s = 'abcde' OR s LIKE 'abc%' OR s < 'b' OR s IN ('a', '')",
        "SELECT id FROM k WHERE p = 1.5 OR p < 999 OR p IN (1.25, 2) OR p = NULL",
        "SELECT id FROM k WHERE x = TIMESTAMP '2020-01-01 00:00:00'",
        "SELECT id FROM k WHERE n = (SELECT 2) OR n = 1 + 1 OR n = COALESCE(NULL, 2)",
        // Two constants MySQL compares once, as the two values.
        "SELECT id FROM k WHERE 1.5 < 2.5 AND 'abcdefgh' <> 'b'",
        // A value the query computes is in no key.
        "SELECT id FROM k WHERE n + 0 > 2.5 AND COALESCE(n, 0) = 1.5 AND -n < 0.5",
        "SELECT id FROM k WHERE (SELECT MAX(n) FROM k) > 2.5",
        "SELECT id FROM k WHERE CASE WHEN id = 1 THEN s ELSE s END = 'abcdefgh'",
    ] {
        mysql_over(ddl, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // Three digits: more than every TINYINT holds, and the pair has one.
    for a in [
        "SELECT id FROM k WHERE t BETWEEN -300 AND 1",
        "SELECT id FROM k WHERE 300 IN (SELECT t FROM k)",
        "SELECT id FROM k WHERE id = 100",
    ] {
        let (kind, why) = refusal_of(mysql_over(tiny, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(held), "{a}\n  refused for: {why}");
    }
    for a in ["SELECT id FROM k WHERE t BETWEEN -99 AND 1", "SELECT id FROM k WHERE 99 IN (SELECT t FROM k)"] {
        mysql_over(tiny, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // What the widest types hold.
    let wide = "CREATE TABLE k (id BIGINT PRIMARY KEY, x DATETIME(3), s TEXT, p DECIMAL(40,10));";
    let long = "x".repeat(300);
    for a in [
        "SELECT id FROM k WHERE id = 123456789012345678".to_string(),
        "SELECT id FROM k WHERE x = TIMESTAMP '2020-01-01 00:00:00.5' OR x < TIMESTAMP '2020-01-01 00:00:00.125'".to_string(),
        format!("SELECT id FROM k WHERE s = '{long}'"),
        "SELECT id FROM k WHERE p > 123456789012345678901234567890.0123456789".to_string(),
    ] {
        mysql_over(wide, &a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    for a in [
        "SELECT id FROM k WHERE id = 1234567890123456789",
        "SELECT id FROM k WHERE x = TIMESTAMP '2020-01-01 00:00:00.1234'",
        "SELECT id FROM k WHERE p > 0.12345678901",
    ] {
        let (kind, why) = refusal_of(mysql_over(wide, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(held), "{a}\n  refused for: {why}");
    }
}

/// A string MySQL computes once, before it reads a row (a subquery that names no column around it,
/// a `CASE` over one), is a constant to it though the plan has no constant there: where MySQL reads
/// the column off a key it cuts the string to the column's length first, and
/// `s IN ((SELECT w FROM e WHERE id = 3), 'abd')` under `DISTINCT g`, over a key on `(g, s)`, loses
/// the group that has `'abd'` where the subquery's string is longer than `s`. So is a column of a
/// derived table that spells a string, `(SELECT g, s, 'abcdefgh' AS c FROM k) d`: MySQL reads the
/// derived table's query in its place. Such a string is compared with a column where no string
/// column of the pair is shorter than it may be.
#[test]
fn a_string_computed_once_is_compared_with_a_column_no_shorter() {
    let two = "CREATE TABLE k (id INT PRIMARY KEY, g INT NOT NULL, s VARCHAR(3), KEY (g, s));
               CREATE TABLE e (id INT PRIMARY KEY, w VARCHAR(10));";
    let one = "CREATE TABLE k (id INT PRIMARY KEY, g INT NOT NULL, s VARCHAR(3), KEY (g, s));
               CREATE TABLE e (id INT PRIMARY KEY, w VARCHAR(3));";
    let whole = "SELECT g FROM k";
    let once = "a string MySQL may compute once";
    // A string off a column, which is as long as the longest column of the pair for all the check
    // follows.
    let off_a_column = [
        "SELECT DISTINCT g FROM k WHERE s IN ((SELECT w FROM e WHERE id = 3), 'abd')",
        "SELECT DISTINCT g FROM k WHERE s = (SELECT w FROM e WHERE id = 3) OR s = 'abd'",
        "SELECT g FROM k WHERE s = (SELECT MAX(w) FROM e) GROUP BY g",
        "SELECT g FROM k WHERE s < (SELECT w FROM e WHERE id = 3)",
        "SELECT g FROM k WHERE (SELECT w FROM e WHERE id = 3) >= s",
        "SELECT g FROM k WHERE s LIKE (SELECT w FROM e WHERE id = 3)",
        "SELECT g FROM k WHERE s = COALESCE((SELECT w FROM e WHERE id = 3), 'abd')",
        "SELECT g FROM k WHERE s = CASE WHEN EXISTS (SELECT 1 FROM e) THEN (SELECT MIN(w) FROM e) ELSE 'x' END",
        "SELECT g FROM k WHERE (SELECT w FROM e WHERE id = 3) IN (SELECT s FROM k)",
        // The column of a derived table, and a key of a grouped query, may be the table's.
        "SELECT z.g FROM (SELECT g, s FROM k) z WHERE z.s = (SELECT w FROM e WHERE id = 3)",
        "SELECT MAX(g) AS g FROM k GROUP BY s HAVING s = (SELECT e.w FROM e WHERE e.id = 3)",
        // A column that is the subquery, by the name a derived table gives it.
        "SELECT DISTINCT d.g FROM (SELECT g, s, (SELECT e.w FROM e WHERE e.id = 3) AS c FROM k) d WHERE d.s IN (d.c, 'abd')",
        "WITH d AS (SELECT g, s, (SELECT MAX(w) FROM e) AS c FROM k) SELECT g FROM d WHERE c = s",
    ];
    // A string the subquery spells.
    let spelled = [
        "SELECT g FROM k WHERE s = (SELECT MAX('abcdefgh') FROM e)",
        "SELECT DISTINCT g FROM k WHERE s IN (CASE WHEN EXISTS (SELECT 1 FROM e) THEN 'abcdefgh' ELSE 'x' END, 'abd')",
        "SELECT g FROM k WHERE s = COALESCE((SELECT MIN('ab') FROM e), 'abcd')",
        // And one a derived table spells, where it stands and in a query inside.
        "SELECT DISTINCT d.g FROM (SELECT g, s, 'abcdefgh' AS c FROM k) d WHERE d.s IN (d.c, 'abd')",
        "SELECT DISTINCT d.g FROM (SELECT g, s, 'abcdefgh' AS c FROM k) d WHERE d.s = d.c OR d.s = 'abd'",
        "WITH d AS (SELECT g, s, 'abcdefgh' AS c FROM k) SELECT g FROM d WHERE s LIKE c",
        "SELECT d.c FROM (SELECT 'abcdefgh' AS c FROM e) d WHERE EXISTS (SELECT 1 FROM k WHERE k.s = d.c)",
        "SELECT g FROM k WHERE s = CASE WHEN id = 1 THEN 'abcdefgh' ELSE s END",
        // `CONCAT` of a string MySQL computes once is one, of the characters of both.
        "SELECT g FROM k WHERE s = CONCAT((SELECT e.w FROM e WHERE e.id = 3), 'x')",
        "SELECT d.g FROM (SELECT g, s, CONCAT('ab', 'cd') AS c FROM k) d WHERE d.s = d.c",
        "SELECT g FROM k WHERE s = IFNULL((SELECT MIN('ab') FROM e), 'abcd')",
        "SELECT g FROM k WHERE s <=> IF(EXISTS (SELECT 1 FROM e), 'abcdefgh', 'x')",
    ];
    for a in off_a_column.iter().chain(&spelled) {
        let (kind, why) = refusal_of(mysql_over(two, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(once), "{a}\n  refused for: {why}");
    }
    // Where every string column of the pair is of one length, no string off a column is longer.
    for a in off_a_column {
        mysql_over(one, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    for a in spelled {
        let (kind, why) = refusal_of(mysql_over(one, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains(once), "{a}\n  refused for: {why}");
    }
    // What a subquery returns off a column of its own is as long as any string in its sight.
    mysql_over(one, "SELECT g FROM k WHERE s = (SELECT MAX('abc') FROM e)", whole).unwrap();
    refusal_of(mysql_over(two, "SELECT g FROM k WHERE s = (SELECT MAX('abc') FROM e)", whole), "MAX('abc')");
    for a in [
        // A string no longer than the shortest column.
        "SELECT DISTINCT g FROM k WHERE s IN (CASE WHEN EXISTS (SELECT 1 FROM e) THEN 'abc' ELSE 'x' END, 'abd')",
        "SELECT DISTINCT d.g FROM (SELECT g, s, 'abc' AS c FROM k) d WHERE d.s IN (d.c, 'abd')",
        // Two values that change from row to row: MySQL compares them as the two strings.
        "SELECT k.g FROM k JOIN e ON k.s = e.w",
        "SELECT g FROM k WHERE s IN (SELECT w FROM e)",
        "SELECT g FROM k WHERE EXISTS (SELECT 1 FROM e WHERE e.w = k.s)",
        // A value the query computes is in no key.
        "SELECT g FROM k WHERE COALESCE(s, 'x') = (SELECT w FROM e WHERE id = 3)",
        "SELECT g FROM k WHERE CASE WHEN id = 1 THEN s ELSE s END = (SELECT w FROM e WHERE id = 3)",
        // No string is compared.
        "SELECT g FROM k WHERE id = (SELECT MAX(id) FROM e)",
        "SELECT g, (SELECT MAX(w) FROM e) AS longest FROM k",
    ] {
        mysql_over(two, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
    // A `TEXT` holds 65,535 bytes: 16,383 characters whatever they are, and four times as many of
    // one byte each. So a string off a `TEXT` may be longer than a `TEXT` is known to hold.
    let text = "CREATE TABLE k (id INT PRIMARY KEY, g INT NOT NULL, s TEXT);
                CREATE TABLE e (id INT PRIMARY KEY, w TEXT);";
    let a = "SELECT g FROM k WHERE s = (SELECT w FROM e WHERE id = 3)";
    let (kind, why) = refusal_of(mysql_over(text, a, whole), a);
    assert_eq!(kind, "unsupported", "{a}: {why}");
    assert!(why.contains(once), "{a}\n  refused for: {why}");
    mysql_over(text, "SELECT k.g FROM k JOIN e ON k.s = e.w", whole).unwrap();
}

/// A `DATETIME(n)` keeps `n` digits of a second, and MySQL rounds a value with more to the digits
/// of a key it looks the value up by. Two dates and times that are not constants are compared
/// where both keep one known number of digits.
#[test]
fn two_times_are_compared_where_they_keep_the_same_digits_of_a_second() {
    let two = "CREATE TABLE e (id INT PRIMARY KEY, a DATETIME, b DATETIME(6), KEY (a));";
    let whole = "SELECT id FROM e";
    for a in [
        "SELECT id FROM e WHERE a = b",
        "SELECT x.id FROM e x JOIN e y ON x.a < y.b",
        "SELECT x.id FROM e x JOIN e y ON x.a = y.a",
        "SELECT id FROM e WHERE a IN (SELECT b FROM e)",
        "SELECT id FROM e WHERE a = CASE WHEN id = 1 THEN b ELSE a END",
        "SELECT x.id FROM e x JOIN (SELECT MAX(b) AS m FROM e) z ON x.a = z.m",
        "SELECT id FROM e WHERE TIMESTAMP '2020-01-01 00:00:00' IN (SELECT a FROM e)",
    ] {
        let (kind, why) = refusal_of(mysql_over(two, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("keep the same digits of a second"), "{a}\n  refused for: {why}");
    }
    // Against a constant with no more digits than either keeps.
    mysql_over(two, "SELECT id FROM e WHERE a > TIMESTAMP '2020-01-01 00:00:00' AND b <= TIMESTAMP '2020-01-01 00:00:00'", whole)
        .unwrap();
    for one in [
        "CREATE TABLE e (id INT PRIMARY KEY, a DATETIME, b DATETIME, KEY (a));",
        "CREATE TABLE e (id INT PRIMARY KEY, a DATETIME(6) NOT NULL, b DATETIME(6));",
    ] {
        for a in [
            "SELECT id FROM e WHERE a = b",
            "SELECT x.id FROM e x JOIN e y ON x.a < y.b",
            "SELECT id FROM e WHERE a IN (SELECT b FROM e)",
            "SELECT id FROM e WHERE a = CASE WHEN id = 1 THEN b ELSE a END",
            "SELECT x.id FROM e x JOIN (SELECT MAX(b) AS m FROM e) z ON x.a = z.m",
        ] {
            mysql_over(one, a, whole).unwrap_or_else(|e| panic!("{one}\n{a}\n  refused: {e}"));
        }
    }
}

/// A `DATE` or `DATETIME` column may hold the zero date. Where a scalar subquery returns it into an
/// expression MySQL reads NULL: `d = (SELECT MIN(d) FROM s)` finds no row where the least `d` is
/// the zero date, and the same rows joined find it.
#[test]
fn a_scalar_subquery_returns_no_date_off_a_column() {
    let ddl = "CREATE TABLE s (id INT PRIMARY KEY, d DATE NOT NULL, n DATE, t DATETIME);";
    let whole = "SELECT id FROM s";
    for a in [
        "SELECT id FROM s WHERE d = (SELECT MIN(d) FROM s)",
        "SELECT id FROM s WHERE n < (SELECT MAX(n) FROM s)",
        "SELECT id FROM s x WHERE t = (SELECT y.t FROM s y WHERE y.id = x.id)",
        "SELECT id FROM s WHERE (SELECT MAX(n) FROM s) IS NULL",
        "SELECT id, (SELECT MAX(n) FROM s) AS m FROM s",
        "SELECT id FROM s WHERE d = CASE WHEN id = 1 THEN (SELECT MIN(n) FROM s) ELSE d END",
        "SELECT z.id FROM (SELECT id, (SELECT MIN(n) FROM s) AS m FROM s) z WHERE z.m < DATE '2020-01-01'",
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("a scalar subquery that returns a DATE or a DATETIME off a column"), "{a}\n  refused for: {why}");
    }
    for a in [
        // The same rows, joined and looked up: there MySQL reads the date.
        "SELECT s.id FROM s JOIN (SELECT MIN(d) AS m FROM s) z ON s.d = z.m",
        "SELECT id FROM s WHERE d IN (SELECT MIN(d) FROM s)",
        // A date the subquery spells, and a value that is no date.
        "SELECT id FROM s WHERE d = (SELECT DATE '2020-01-01')",
        "SELECT id FROM s WHERE id = (SELECT MAX(id) FROM s)",
    ] {
        mysql_over(ddl, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// Where `MIN` or `MAX` takes the zero date, a comparison of what a `CASE` or `COALESCE` returns of
/// it reads NULL on some of MySQL's paths: `HAVING CASE WHEN TRUE THEN MIN(d) END < DATE
/// '2000-01-01'` holds of no group whose least `d` is the zero date, through a derived table too,
/// and grouped, the answer differs with the table's keys. The aggregate compared as it is, and a
/// `CASE` over a column, read the date.
#[test]
fn a_case_returns_no_date_an_aggregate_takes_off_a_column() {
    let ddl = "CREATE TABLE s (id INT PRIMARY KEY, g INT, d DATE NOT NULL, n DATE, t DATETIME NOT NULL);
               CREATE TABLE k (id INT PRIMARY KEY, a INT);
               CREATE TABLE f (id INT PRIMARY KEY, g INT, v VARCHAR(9));";
    let whole = "SELECT id FROM s";
    for a in [
        "SELECT COUNT(*) AS c FROM s HAVING CASE WHEN TRUE THEN MIN(d) END < DATE '2000-01-01'",
        "SELECT g FROM s GROUP BY g HAVING CASE WHEN g > 0 THEN MAX(n) END = DATE '2020-01-01'",
        "SELECT COUNT(*) AS c FROM s HAVING CASE WHEN TRUE THEN CASE WHEN TRUE THEN MIN(d) END END < DATE '2000-01-01'",
        "SELECT COUNT(*) AS c FROM s HAVING COALESCE(MIN(d), DATE '2030-01-01') < DATE '2000-01-01'",
        // A select item too, which a query further out may compare: MySQL moves the comparison in.
        "SELECT g, CASE WHEN g > 0 THEN MIN(t) ELSE NULL END AS m FROM s GROUP BY g",
        "SELECT q.g FROM (SELECT g, CASE WHEN TRUE THEN MIN(d) END AS c FROM s GROUP BY g) q WHERE q.c < DATE '2000-01-01'",
        "SELECT id FROM s WHERE d IN (SELECT CASE WHEN TRUE THEN MIN(d) END FROM s)",
        "SELECT k.id FROM k WHERE EXISTS (SELECT 1 FROM s HAVING CASE WHEN TRUE THEN MAX(t) END > TIMESTAMP '2000-01-01 00:00:00')",
        // An aggregate of a derived table, of a WITH query, of one side of a set operation.
        "SELECT k.id FROM k, (SELECT MIN(d) AS m FROM s) q WHERE CASE WHEN k.a = 1 THEN q.m END < DATE '2000-01-01'",
        "SELECT q.g FROM (SELECT g, MIN(d) AS m FROM s GROUP BY g) q WHERE COALESCE(q.m, DATE '2030-01-01') < DATE '2000-01-01'",
        "WITH q AS (SELECT MIN(n) AS m FROM s) SELECT k.id FROM k, q WHERE CASE WHEN TRUE THEN q.m END < DATE '2000-01-01'",
        "SELECT q.m FROM (SELECT MIN(d) AS m FROM s UNION ALL SELECT d FROM s) q WHERE CASE WHEN TRUE THEN q.m END < DATE '2000-01-01'",
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("that may be the value of MIN or MAX over a column"), "{a}\n  refused for: {why}");
    }
    for a in [
        // A CASE over a column, and an aggregate of one.
        "SELECT id FROM s WHERE CASE WHEN g > 0 THEN d END < DATE '2000-01-01'",
        "SELECT COUNT(*) AS c FROM s HAVING MIN(CASE WHEN g > 0 THEN d END) < DATE '2000-01-01'",
        "SELECT q.id FROM (SELECT id, CASE WHEN g > 0 THEN d END AS c FROM s) q WHERE q.c < DATE '2000-01-01'",
        // The aggregate compared as it is, in a WHEN too, and with a CASE over a date the query spells.
        "SELECT k.id FROM k, (SELECT MIN(d) AS m FROM s) q WHERE q.m < DATE '2000-01-01'",
        "SELECT g FROM s GROUP BY g HAVING CASE WHEN MIN(d) < DATE '2000-01-01' THEN 1 ELSE 0 END = 1",
        "SELECT g FROM s GROUP BY g HAVING MIN(d) < CASE WHEN g > 0 THEN DATE '2000-01-01' END",
        "SELECT k.id FROM k, (SELECT MIN(d) AS m FROM s) q WHERE CASE WHEN k.a = 1 THEN DATE '2000-01-01' END > q.m",
        // A CASE over an aggregate that is no date.
        "SELECT g FROM s GROUP BY g HAVING CASE WHEN COUNT(*) > 1 THEN MIN(id) END > 1",
        "SELECT g FROM f GROUP BY g HAVING CASE WHEN TRUE THEN MIN(v) END = 'a'",
    ] {
        mysql_over(ddl, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// MySQL merges a derived table or a `WITH` query into the query around it and folds what it can of
/// a column to a constant; on a row an outer join fills with NULL it reads the constant, not NULL.
/// So a query it merges on the side that may be NULL selects columns only.
#[test]
fn a_merged_query_under_an_outer_join_selects_columns() {
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, k INT);
               CREATE TABLE u (id INT PRIMARY KEY, k INT, n INT NOT NULL);
               CREATE TABLE w (id INT PRIMARY KEY, k INT);";
    let whole = "SELECT id FROM t";
    for a in [
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, 1 + 1 AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, -1 AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, COALESCE(1, 2) AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, CASE WHEN u.n IS NULL THEN 1 ELSE 0 END AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, DATE '2020-01-01' AS x FROM u) d ON d.k = t.k",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, (SELECT COUNT(*) FROM w) AS x FROM u) d ON d.k = t.k",
        // A literal, which MySQL reads as its value where a later join compares the column.
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, 1 AS x FROM u) d ON d.k = t.k JOIN w ON w.k = d.x",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, 'a' AS x FROM u) d ON d.k = t.k",
        // A value over a column, which MySQL may fold too.
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, u.n + 1 AS x FROM u) d ON d.k = t.k",
        // A WITH query, RIGHT JOIN, a query nested in another, and in a join under the outer one.
        "WITH d AS (SELECT u.k, 1 + 1 AS x FROM u) SELECT t.id FROM t LEFT JOIN d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM (SELECT u.k, 1 + 1 AS x FROM u) d RIGHT JOIN t ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT e.k, e.x FROM (SELECT u.k, 1 + 1 AS x FROM u) e) d ON d.k = t.k",
        "SELECT t.id FROM t LEFT JOIN (SELECT w.k, d.x FROM w JOIN (SELECT u.k, 1 + 1 AS x FROM u) d ON d.k = w.k) e ON e.k = t.k",
        // A query over a grouped one is merged; the plan cannot tell a grouping's own select list
        // from it.
        "SELECT t.id FROM t LEFT JOIN (SELECT g.k, 1 + 1 AS x FROM (SELECT u.k FROM u GROUP BY u.k) g) d ON d.k = t.k",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, COUNT(*) + 1 AS c FROM u GROUP BY u.k) d ON d.k = t.k",
        // The outer join inside a derived table, and inside a subquery.
        "SELECT e.id FROM (SELECT t.id, d.x FROM t LEFT JOIN (SELECT u.k, 1 + 1 AS x FROM u) d ON d.k = t.k) e WHERE e.x IS NULL",
        "SELECT t.id FROM t WHERE EXISTS (SELECT 1 FROM w LEFT JOIN (SELECT u.k, 1 + 1 AS x FROM u) d ON d.k = w.k WHERE d.x IS NULL)",
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, whole), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("on the side of an outer join that may be NULL"), "{a}\n  refused for: {why}");
    }
    for a in [
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, u.n AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN u ON u.k = t.k WHERE u.n IS NULL",
        // What MySQL does not merge: a grouping, a LIMIT, a set operation, a query of no table.
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, COUNT(*) AS c FROM u GROUP BY u.k) d ON d.k = t.k WHERE d.c IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT DISTINCT u.k, 1 + 1 AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, 1 + 1 AS x FROM u LIMIT 5) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT u.k, 1 + 1 AS x FROM u UNION ALL SELECT w.k, 2 FROM w) d ON d.k = t.k WHERE d.x IS NULL",
        "SELECT t.id FROM t LEFT JOIN (SELECT 1 AS k, 2 AS x) d ON d.k = t.k WHERE d.x IS NULL",
        // The side no outer join fills with NULL.
        "SELECT t.id FROM t JOIN (SELECT u.k, 1 + 1 AS x FROM u) d ON d.k = t.k WHERE d.x = 2",
        "SELECT d.k FROM (SELECT u.k, 1 + 1 AS x FROM u) d LEFT JOIN t ON t.k = d.k WHERE d.x = 2",
    ] {
        mysql_over(ddl, a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
}

/// MySQL removes the duplicates of a `UNION` by a unique key on its columns, and where it reads
/// `x IS NULL OR x = 0` off that key it finds one row at most, though the NULL and the 0 are two. So
/// over such a column a null test stands only as a condition of its own.
#[test]
fn a_null_test_of_a_union_column_stands_alone() {
    let ddl = "CREATE TABLE u (id INT PRIMARY KEY, k INT, j INT, n INT NOT NULL);
               CREATE TABLE v (id INT PRIMARY KEY, j INT);";
    let whole = "SELECT id FROM v";
    let union = "(SELECT j AS x FROM u UNION SELECT n FROM u)";
    for a in [
        format!("WITH c AS {union} SELECT c1.x FROM c c1 WHERE (c1.x IS NULL OR c1.x = 0) AND EXISTS (SELECT 1 FROM c c2)"),
        format!("SELECT d.x FROM {union} d WHERE d.x IS NULL OR d.x = 0"),
        format!("SELECT d.x FROM {union} d WHERE 0 = d.x OR d.x IS NULL"),
        format!("SELECT d.x FROM {union} d WHERE NOT (d.x IS NOT NULL AND d.x <> 0)"),
        format!("SELECT d.x FROM {union} d WHERE CASE WHEN d.x IS NULL THEN 1 ELSE 0 END = 1"),
        format!("SELECT d.x FROM {union} d GROUP BY d.x HAVING d.x IS NULL OR d.x = 0"),
        format!("SELECT v.id FROM v JOIN {union} d ON d.x = v.j OR d.x IS NULL"),
        format!("SELECT v.id FROM v LEFT JOIN {union} d ON d.x IS NULL OR d.x = 0"),
        // A column beside one of the union, which MySQL may put in its place.
        format!("SELECT v.id FROM v, {union} d WHERE v.j IS NULL OR v.j = d.x"),
        // Through a query over the union, and from a subquery on either side.
        format!("SELECT e.x FROM (SELECT d.x FROM {union} d) e WHERE e.x IS NULL OR e.x = 0"),
        format!("SELECT v.id FROM v WHERE (SELECT COUNT(*) FROM {union} d WHERE d.x = v.j OR d.x IS NULL) > 1"),
        format!("SELECT d.x FROM {union} d WHERE EXISTS (SELECT 1 FROM v WHERE v.j = d.x OR d.x IS NULL)"),
        // The spellings of a null test only MySQL has, and `<=>` beside another condition.
        format!("SELECT d.x FROM {union} d WHERE d.x <=> NULL OR d.x = 0"),
        format!("SELECT d.x FROM {union} d WHERE NOT (d.x <=> 0) OR d.x = 1"),
        format!("SELECT v.id FROM v JOIN {union} d ON d.x <=> v.j OR d.x = 0"),
        format!("SELECT d.x FROM {union} d WHERE ISNULL(d.x) OR d.x = 0"),
        format!("SELECT d.x FROM {union} d WHERE IF(d.x IS NULL, 1, 0) = 1"),
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, &a, whole), &a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("over a column of a UNION that removes duplicates"), "{a}\n  refused for: {why}");
    }
    for a in [
        format!("SELECT d.x FROM {union} d WHERE d.x IS NULL"),
        format!("SELECT d.x FROM {union} d WHERE d.x IS NOT NULL AND d.x = 0"),
        format!("SELECT v.id FROM v LEFT JOIN {union} d ON d.x = v.j WHERE d.x IS NULL"),
        // A union that keeps duplicates, and the other set operations and DISTINCT.
        "SELECT d.x FROM (SELECT j AS x FROM u UNION ALL SELECT n FROM u) d WHERE d.x IS NULL OR d.x = 0".to_string(),
        "SELECT d.x FROM (SELECT j AS x FROM u INTERSECT SELECT j FROM v) d WHERE d.x IS NULL OR d.x = 0".to_string(),
        "SELECT d.x FROM (SELECT DISTINCT j AS x FROM u) d WHERE d.x IS NULL OR d.x = 0".to_string(),
        // The union's own queries, and a union under IN.
        "SELECT u.j FROM u WHERE u.j IS NULL OR u.j = 0 UNION SELECT u.n FROM u".to_string(),
        format!("SELECT v.id FROM v WHERE v.j IN {union} OR v.j IS NULL"),
        // `<=>` standing alone, and IFNULL, which reads no key.
        format!("SELECT d.x FROM {union} d WHERE d.x <=> NULL"),
        format!("SELECT v.id FROM v JOIN {union} d ON d.x <=> v.j"),
        format!("SELECT d.x FROM {union} d WHERE IFNULL(d.x, 0) = 0"),
    ] {
        mysql_over(ddl, &a, whole).unwrap_or_else(|e| panic!("{a}\n  refused: {e}"));
    }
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
        ("SELECT id FROM Emp WHERE salary > 1.5 AND dept < 2 AND -1 <= salary", whole),
        ("SELECT id FROM Emp WHERE salary = 10000000 OR salary = 99999999.99", whole),
        ("SELECT id FROM Emp WHERE salary IN (1, 2.5) OR salary BETWEEN 1 AND 2.12", whole),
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
    // A column need not be declared to be one MySQL takes for NOT NULL: `COALESCE(n, DATE '…')`
    // in a derived table is such a date, over a column that may be NULL. A COALESCE that may
    // return the zero date is held to the rule above.
    for a in [
        "SELECT x.id FROM (SELECT id, COALESCE(n, DATE '2020-01-01') AS e FROM f) x WHERE x.e IS NULL",
        "SELECT id FROM f WHERE COALESCE(n, n) IS NULL",
    ] {
        let (kind, why) = refusal_of(mysql_over(ddl, a, "SELECT id FROM f WHERE FALSE"), a);
        assert_eq!(kind, "unsupported", "{a}: {why}");
        assert!(why.contains("MySQL finds the zero date 0000-00-00 with IS NULL"), "{a}\n  refused for: {why}");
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
        // `1e` is one name to MySQL and `1.e` nothing; the parser reads a number and its alias.
        ("SELECT 1e FROM Emp", "right after a number"),
        ("SELECT 1.e FROM Emp", "right after a number"),
        ("SELECT 1a FROM Emp", "does not begin with a digit"),
        // The parser reads `LIMIT ALL` as no limit.
        ("SELECT id FROM Emp LIMIT ALL", "LIMIT ALL"),
        ("SELECT id FROM Emp ORDER BY id limit all", "LIMIT ALL"),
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
        mysql(&format!("SELECT id FROM Emp WHERE id + 0 = {n}"), whole).unwrap();
    }
}

/// MySQL takes `end` for a column label, as it does for a name: `SELECT 1 end FROM Emp` is a row for
/// each row of `Emp`. The parser's statement loop stopped at the word and returned `SELECT 1`, one
/// plan with the other side, and dropped whatever came after (#420).
#[test]
fn the_text_is_read_to_its_end() {
    for (a, b) in [
        ("SELECT 1", "SELECT 1 end FROM Emp"),
        ("SELECT 1 end FROM Emp", "SELECT 1"),
        ("SELECT 1", "SELECT 1 END FROM Emp"),
        ("SELECT id FROM Emp", "SELECT id FROM Emp WHERE id > 0 end"),
    ] {
        let (kind, why) = refusal(a, b);
        assert!(why.contains("end of statement, found: "), "{a} / {b}: {kind}: {why}");
    }
    // A statement after the word is not lost on the way: the refusal is of the word.
    let src = format!("{MY_DDL}\nSELECT 1;\nSELECT 1 end FROM Emp;\nSELECT 2;\nSELECT 3;\n");
    let (_, why) = refusal_of(lower_with_dialect(&src, CatalogSource::Declared, Dialect::MySql), "SELECT 1 end");
    assert!(why.contains("end of statement, found: end"), "{why}");
    // Where the parser reads the word as MySQL does, nothing changes: a label after `AS`, a name
    // in backticks, the `END` of a `CASE`.
    let ddl = "CREATE TABLE t (id INT NOT NULL, `end` INT);";
    for q in [
        "SELECT 1 AS end FROM t",
        "SELECT 1 AS `end` FROM t",
        "SELECT `end` FROM t",
        "SELECT CASE WHEN id > 0 THEN 1 END AS c FROM t",
    ] {
        let got = mysql_over(ddl, q, q);
        assert!(got.is_ok(), "{q}: {got:?}");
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
    // A column that says NULL may hold one, in an index and under UNIQUE too.
    let plan = lowered("CREATE TABLE t (a INT NULL, b INT NULL UNIQUE, c INT NULL DEFAULT NULL, KEY ab (a, b), INDEX (c))");
    assert_eq!(plan["schemas"][0]["nullable"], serde_json::json!([true, true, true]));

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
        // An index says nothing of the rows, and one over an expression changes how MySQL reads
        // that expression in a query: off the key, at the key's type.
        ("CREATE TABLE t (a DATETIME, KEY f ((CASE WHEN a IS NULL THEN a ELSE a END)))", "not a column by its name"),
        ("CREATE TABLE t (a INT, INDEX ((a + 1)))", "not a column by its name"),
        ("CREATE TABLE t (a VARCHAR(10), KEY (a(3)))", "not a column by its name"),
        ("CREATE TABLE t (a INT, KEY (b))", "not a column of t"),
        // The last of NULL and NOT NULL is the one MySQL goes by, and a primary key that says NULL
        // is an error there.
        ("CREATE TABLE t (a INT NOT NULL NULL)", "says NULL and also NOT NULL"),
        ("CREATE TABLE t (a INT NOT NULL DEFAULT 5 NULL)", "says NULL and also NOT NULL"),
        ("CREATE TABLE t (a INT NULL NOT NULL)", "says NULL and also NOT NULL"),
        ("CREATE TABLE t (a INT NULL PRIMARY KEY)", "says NULL and also NOT NULL"),
        ("CREATE TABLE t (a INT PRIMARY KEY NULL)", "says NULL and also NOT NULL"),
        ("CREATE TABLE t (a INT NULL, PRIMARY KEY (a))", "says NULL and is in the primary key"),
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

/// `CHECK`: one MySQL enforces is read as the condition of a `WHERE` over its table is, and the plan
/// holds what no row of the table meets (`violations`, which sqleq-cvc5 asserts) as PostgreSQL's
/// reading of the same constraint has it. One MySQL keeps and does not check, or computes otherwise
/// than the plan, is left out, and the pair is read without it. One MySQL rejects is not read.
#[test]
fn a_check_mysql_enforces_is_read_as_a_condition_over_its_table() {
    let q = ("SELECT * FROM t", "SELECT * FROM t WHERE TRUE");
    let violations = |plan: &Value| -> Vec<Value> {
        plan["schemas"].as_array().unwrap().iter().map(|s| s["violations"].clone()).collect()
    };
    let mysql_plan =
        |ddl: &str| mysql_over(&format!("{ddl};"), q.0, q.1).unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"));
    let postgres_plan = |ddl: &str| {
        lower_with(&format!("{ddl};\n{};\n{};\n", q.0, q.1), CatalogSource::Declared)
            .unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"))
    };
    for (my, pg) in [
        ("CREATE TABLE t (a INT NOT NULL, CHECK (a > 0))", r#"CREATE TABLE "t" ("a" INT NOT NULL, CHECK ("a" > 0))"#),
        // A column's CHECK is the table's, after the columns; a name changes nothing; a column is
        // matched in any case, and under any table's name.
        (
            "CREATE TABLE t (a INT CHECK (a > 0), b INT, CONSTRAINT c CHECK (A < t.B))",
            r#"CREATE TABLE "t" ("a" INT, "b" INT, CHECK ("a" > 0), CHECK ("a" < "b"))"#,
        ),
        ("CREATE TABLE t (a INT CONSTRAINT y CHECK (a <=> 1))", r#"CREATE TABLE "t" ("a" INT, CHECK ("a" IS NOT DISTINCT FROM 1))"#),
        // A string in double quotes, and strings compared and matched as they are.
        (
            r#"CREATE TABLE t (s VARCHAR(5), CHECK (s <> "x" AND s LIKE 'a%'))"#,
            r#"CREATE TABLE "t" ("s" VARCHAR(5), CHECK ("s" <> 'x' AND "s" LIKE 'a%'))"#,
        ),
        (
            "CREATE TABLE t (a INT, CHECK (IFNULL(a, 1) > 0 AND a IN (1, 2) AND ISNULL(a) IS NOT TRUE))",
            r#"CREATE TABLE "t" ("a" INT, CHECK (COALESCE("a", 1) > 0 AND "a" IN (1, 2) AND ("a" IS NULL) IS NOT TRUE))"#,
        ),
        // A number as a condition is the test MySQL makes of it.
        ("CREATE TABLE t (a INT, CHECK (NOT a))", r#"CREATE TABLE "t" ("a" INT, CHECK (NOT ("a" <> 0)))"#),
        (
            "CREATE TABLE t (d DATE, x DECIMAL(5,2), CHECK (d > DATE '2020-01-01' AND x >= 0))",
            r#"CREATE TABLE "t" ("d" DATE, "x" NUMERIC(5,2), CHECK ("d" > DATE '2020-01-01' AND "x" >= 0))"#,
        ),
        // A literal compared with a string column takes the column's collation, through IFNULL,
        // COALESCE, CASE and IF too.
        (
            "CREATE TABLE t (a INT, s VARCHAR(5), CHECK (IFNULL(s, 'x') <> 'X' AND IF(a > 0, s, 'y') <> 'Y'))",
            r#"CREATE TABLE "t" ("a" INT, "s" VARCHAR(5), CHECK (COALESCE("s", 'x') <> 'X' AND CASE WHEN "a" > 0 THEN "s" ELSE 'y' END <> 'Y'))"#,
        ),
    ] {
        let read = violations(&mysql_plan(my));
        assert!(read.iter().all(|v| !v.is_null()), "{my}: no CHECK reached the plan");
        assert_eq!(read, violations(&postgres_plan(pg)), "{my}");
    }
    // Left out: the pair is read, and the plan holds no CHECK.
    for ddl in [
        // MySQL keeps it, and checks no row against it.
        "CREATE TABLE t (a INT, CHECK (a > 0) NOT ENFORCED)",
        "CREATE TABLE t (a INT CHECK (a > 0) NOT ENFORCED)",
        // What the walk of a query refuses: MySQL's `/`, a string compared as a number, a constant
        // an INT column does not hold.
        "CREATE TABLE t (a INT, CHECK (a / 2 = 1))",
        "CREATE TABLE t (s VARCHAR(5), CHECK (s = 1))",
        "CREATE TABLE t (a INT, CHECK (a > 2.5))",
        // MySQL reads t's column under another table's name; the lowering does not.
        "CREATE TABLE t (a INT, CHECK (u.a > 0))",
        // A call the dialect does not read, at the top or under a condition.
        "CREATE TABLE t (s VARCHAR(5), CHECK (REGEXP_LIKE(s, 'a')))",
        "CREATE TABLE t (s VARCHAR(5), CHECK (LENGTH(s) > 0))",
        // Strings compared with no string column among them: MySQL compares a CHECK's literals
        // under utf8mb4_0900_ai_ci, so 'a' = 'A' there.
        "CREATE TABLE t (a INT, CHECK ('a' = 'A' OR a > 0))",
        "CREATE TABLE t (a INT, CHECK ('abc' LIKE 'A%' OR a > 0))",
        "CREATE TABLE t (a INT, CHECK ('a' IN ('A', 'B') OR a > 0))",
        "CREATE TABLE t (a INT, CHECK ('a' BETWEEN 'A' AND 'B' OR a > 0))",
        "CREATE TABLE t (a INT, CHECK (COALESCE(NULL, 'a') = 'A' OR a > 0))",
        "CREATE TABLE t (a INT, CHECK (CASE WHEN a > 0 THEN 'pos' ELSE 'neg' END = 'POS'))",
        "CREATE TABLE t (a INT, CHECK (IF(a > 0, 'pos', 'neg') = 'POS'))",
        "CREATE TABLE t (s VARCHAR(5), CHECK (s = 'a' OR 'b' = 'B'))",
    ] {
        assert!(violations(&mysql_plan(ddl)).iter().all(Value::is_null), "{ddl}: a CHECK reached the plan");
    }
    // In a query the same comparison is the session's, under utf8mb4_0900_bin, and is read.
    mysql_over("CREATE TABLE t (a INT);", "SELECT a FROM t WHERE 'a' = 'A'", "SELECT a FROM t").unwrap();
    // A foreign key whose action writes no column, beside a CHECK over that column.
    let plan = mysql_plan(
        "CREATE TABLE p (id INT PRIMARY KEY); \
         CREATE TABLE t (a INT, CHECK (a > 0), FOREIGN KEY (a) REFERENCES p (id) ON DELETE CASCADE ON UPDATE RESTRICT)",
    );
    assert!(violations(&plan)[1].is_array(), "{plan}");
    // Two tables, each with its own.
    let plan = mysql_over(
        "CREATE TABLE u (b INT, CHECK (b < 0)); CREATE TABLE t (a INT, CHECK (a > 0));",
        "SELECT a FROM t JOIN u ON a = b",
        "SELECT a FROM t, u WHERE a = b",
    )
    .unwrap();
    assert!(violations(&plan).iter().all(|v| v.as_array().is_some_and(|v| v.len() == 1)), "{plan}");
    // What MySQL rejects, NOT ENFORCED or not.
    for (ddl, fragment) in [
        ("CREATE TABLE t (a INT, CHECK (a))", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (1))", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (NULL))", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (a) NOT ENFORCED)", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (IF(a > 0, TRUE, FALSE)))", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (COALESCE(a > 0, FALSE)))", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (CASE WHEN a > 0 THEN TRUE END))", "a value where MySQL takes a condition"),
        ("CREATE TABLE t (a INT, CHECK (a IN (SELECT 1)))", "a subquery"),
        ("CREATE TABLE t (a INT, CHECK (EXISTS (SELECT 1)) NOT ENFORCED)", "a subquery"),
        ("CREATE TABLE t (a INT, CHECK (MAX(a) > 0))", "the aggregate MAX"),
        ("CREATE TABLE t (a INT CHECK (b > 0), b INT)", "another column than a"),
        ("CREATE TABLE t (a INT, CHECK (z > 0))", "a column the table does not have"),
        // A column a foreign key's action writes; ON DELETE CASCADE writes none.
        (
            "CREATE TABLE p (id INT PRIMARY KEY); \
             CREATE TABLE t (a INT, CHECK (a > 0), FOREIGN KEY (a) REFERENCES p (id) ON UPDATE CASCADE)",
            "a FOREIGN KEY sets",
        ),
        (
            "CREATE TABLE p (id INT PRIMARY KEY); \
             CREATE TABLE t (a INT, CHECK (A > 0), FOREIGN KEY (a) REFERENCES p (id) ON DELETE SET NULL)",
            "a FOREIGN KEY sets",
        ),
        ("CREATE TABLE t (a INT, CHECK (a > 0) NO INHERIT)", "NO INHERIT"),
        ("CREATE TABLE t (a INT, CONSTRAINT t_chk_1 CHECK (a > 0), CHECK (a < 9))", "a second CHECK constraint"),
        ("CREATE TABLE t (a INT, CONSTRAINT k CHECK (a > 0)); CREATE TABLE u (a INT, CONSTRAINT K CHECK (a > 0))", "a second CHECK constraint"),
        ("CREATE TABLE t (a INT, CONSTRAINT k CHECK (a > 0) NOT ENFORCED, CONSTRAINT k CHECK (a < 9))", "a second CHECK constraint"),
        ("CREATE TABLE B (a INT, CHECK (a > 0)); CREATE TABLE b (a INT, CHECK (a > 0))", "a second CHECK constraint named b_chk_1"),
        (
            "CREATE TABLE abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghi (a INT, CHECK (a > 0))",
            "longer than the 64 characters",
        ),
    ] {
        match mysql_over(&format!("{ddl};"), q.0, q.1) {
            Ok(_) => panic!("lowered, and should have been refused: {ddl}"),
            Err(FrontendError::Unsupported(why)) => {
                assert!(why.contains(fragment), "{ddl}\n  refused for: {why}\n  expected to say: {fragment}")
            }
            Err(e) => panic!("{ddl}\n  refused as another kind than unsupported: {e}"),
        }
    }
}

/// A constraint MySQL holds the rows of a table to that the plan does not carry is named in the
/// table's `left_out`, so that sqleq-cvc5 claims no model with a row that may break it (#462).
/// One MySQL does not enforce is not.
#[test]
fn a_constraint_mysql_enforces_that_the_plan_lacks_is_named() {
    // The tables of a pair over `c` and `p`, each with the fewest rows that break what it lacks.
    let lacks = |ddl: &str| -> Vec<(String, Vec<u64>)> {
        let q = ("SELECT COUNT(*) FROM c, p", "SELECT COUNT(*) FROM c, p WHERE TRUE");
        let plan = mysql_over(&format!("{ddl};"), q.0, q.1).unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"));
        let schemas = plan["schemas"].as_array().unwrap();
        let named = schemas.iter().filter_map(|s| {
            let rows = s["left_out"].as_array()?.iter().map(|l| l["rows"].as_u64().unwrap()).collect();
            Some((s["name"].as_str().unwrap().to_string(), rows))
        });
        named.collect()
    };
    let p = "CREATE TABLE p (id INT PRIMARY KEY)";
    for (ddl, expected) in [
        // Carried, or not enforced, or ignored by MySQL: nothing is lacking.
        (format!("{p}; CREATE TABLE c (x INT, CHECK (x > 0), FOREIGN KEY (x) REFERENCES p (id))"), vec![]),
        (format!("{p}; CREATE TABLE c (x INT, CHECK (x > 0) NOT ENFORCED)"), vec![]),
        (format!("{p}; CREATE TABLE c (x INT REFERENCES p (id))"), vec![]),
        // The issue's CHECK: MySQL compares the two literals without case, which the plan does not.
        (
            format!("{p}; CREATE TABLE c (x INT, CHECK (CASE WHEN x > 0 THEN 'pos' ELSE 'neg' END = 'POS'))"),
            vec![("c", vec![1])],
        ),
        // A CHECK over MySQL's division, which the walk admits in no condition: it never reaches
        // the PostgreSQL text.
        (format!("{p}; CREATE TABLE c (x INT, CHECK (x / 2 >= 1))"), vec![("c", vec![1])]),
        // InnoDB compares the stored bytes of the two columns, which are not their values.
        (
            "CREATE TABLE p (t DATETIME PRIMARY KEY); CREATE TABLE c (x DATETIME(3), FOREIGN KEY (x) REFERENCES p (t))"
                .to_string(),
            vec![("c", vec![1])],
        ),
        // A reference over DECIMALs, which MySQL enforces and the plan carries in neither dialect.
        (
            "CREATE TABLE p (d DECIMAL(10,2) PRIMARY KEY); \
             CREATE TABLE c (x DECIMAL(10,2), FOREIGN KEY (x) REFERENCES p (d))"
                .to_string(),
            vec![("c", vec![1])],
        ),
    ] {
        let expected: Vec<(String, Vec<u64>)> = expected.into_iter().map(|(t, r)| (t.to_string(), r)).collect();
        assert_eq!(lacks(&ddl), expected, "{ddl}");
    }
}

/// `FOREIGN KEY`: one MySQL enforces between columns it compares by their values reaches the plan
/// (`references`, which sqleq-cvc5 asserts) as PostgreSQL's reading of the same constraint has it,
/// `MATCH SIMPLE` whatever `MATCH` says. One between columns InnoDB compares by their stored bytes
/// is left out, and so is a `REFERENCES` on a column, which MySQL ignores; the pair is read without
/// them. One MySQL rejects is not read.
#[test]
fn a_foreign_key_mysql_enforces_reaches_the_plan() {
    let q = ("SELECT COUNT(*) FROM c, p", "SELECT COUNT(*) FROM c, p WHERE TRUE");
    let references = |plan: &Value| -> Vec<Value> {
        plan["schemas"].as_array().unwrap().iter().map(|s| s["references"].clone()).collect()
    };
    let mysql_plan =
        |ddl: &str| mysql_over(&format!("{ddl};"), q.0, q.1).unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"));
    let postgres_plan = |ddl: &str| {
        lower_with(&format!("{ddl};\n{};\n{};\n", q.0, q.1), CatalogSource::Declared)
            .unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"))
    };
    for (my, pg) in [
        (
            "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES p (id))",
            r#"CREATE TABLE "p" ("id" INT PRIMARY KEY); CREATE TABLE "c" ("x" INT, FOREIGN KEY ("x") REFERENCES "p" ("id"))"#,
        ),
        // Two columns, one a DATE, to a primary key in its order; columns matched in any case.
        (
            "CREATE TABLE p (a INT, d DATE, PRIMARY KEY (a, d)); \
             CREATE TABLE c (x INT, y DATE, FOREIGN KEY (X, y) REFERENCES p (A, d))",
            r#"CREATE TABLE "p" ("a" INT, "d" DATE, PRIMARY KEY ("a", "d"));
               CREATE TABLE "c" ("x" INT, "y" DATE, FOREIGN KEY ("x", "y") REFERENCES "p" ("a", "d"))"#,
        ),
        // A UNIQUE key over a column that may be NULL; a name, an index name, MATCH FULL (which MySQL
        // does not read), actions that write no column of the key's NOT NULL.
        (
            "CREATE TABLE p (u INT, UNIQUE (u)); CREATE TABLE c (x INT, \
             CONSTRAINT k FOREIGN KEY i (x) REFERENCES p (u) MATCH FULL ON DELETE CASCADE ON UPDATE SET NULL)",
            r#"CREATE TABLE "p" ("u" INT, UNIQUE ("u")); CREATE TABLE "c" ("x" INT, FOREIGN KEY ("x") REFERENCES "p" ("u"))"#,
        ),
        // Two VARCHARs of two lengths, compared as values; the same widths of integer, and DATETIMEs
        // that keep the same digits.
        (
            "CREATE TABLE p (s VARCHAR(5) PRIMARY KEY); CREATE TABLE c (x VARCHAR(9), FOREIGN KEY (x) REFERENCES p (s))",
            r#"CREATE TABLE "p" ("s" VARCHAR(5) PRIMARY KEY); CREATE TABLE "c" ("x" VARCHAR(9), FOREIGN KEY ("x") REFERENCES "p" ("s"))"#,
        ),
        (
            "CREATE TABLE p (id BIGINT PRIMARY KEY); CREATE TABLE c (x BIGINT, FOREIGN KEY (x) REFERENCES p (id))",
            r#"CREATE TABLE "p" ("id" INT PRIMARY KEY); CREATE TABLE "c" ("x" INT, FOREIGN KEY ("x") REFERENCES "p" ("id"))"#,
        ),
        (
            "CREATE TABLE p (id INT(11) PRIMARY KEY); CREATE TABLE c (x INTEGER, FOREIGN KEY (x) REFERENCES p (id))",
            r#"CREATE TABLE "p" ("id" INT PRIMARY KEY); CREATE TABLE "c" ("x" INT, FOREIGN KEY ("x") REFERENCES "p" ("id"))"#,
        ),
        (
            "CREATE TABLE p (t DATETIME(3) PRIMARY KEY); CREATE TABLE c (x DATETIME(3), FOREIGN KEY (x) REFERENCES p (t))",
            r#"CREATE TABLE "p" ("t" TIMESTAMP PRIMARY KEY); CREATE TABLE "c" ("x" TIMESTAMP, FOREIGN KEY ("x") REFERENCES "p" ("t"))"#,
        ),
        // A table that references itself, by other columns than the key's.
        (
            "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (id INT PRIMARY KEY, up INT, FOREIGN KEY (up) REFERENCES c (id))",
            r#"CREATE TABLE "p" ("id" INT PRIMARY KEY); CREATE TABLE "c" ("id" INT PRIMARY KEY, "up" INT, FOREIGN KEY ("up") REFERENCES "c" ("id"))"#,
        ),
    ] {
        let read = references(&mysql_plan(my));
        assert!(read.iter().any(|r| !r.is_null()), "{my}: no FOREIGN KEY reached the plan");
        assert_eq!(read, references(&postgres_plan(pg)), "{my}");
    }
    // Left out: the pair is read, and the plan holds no reference.
    for ddl in [
        // InnoDB compares the stored bytes, which are not the values: an equal value matches nothing.
        "CREATE TABLE p (t DATETIME PRIMARY KEY); CREATE TABLE c (x DATETIME(3), FOREIGN KEY (x) REFERENCES p (t))",
        "CREATE TABLE p (d DECIMAL(10,2) PRIMARY KEY); CREATE TABLE c (x DECIMAL(10,3), FOREIGN KEY (x) REFERENCES p (d))",
        "CREATE TABLE p (d DATE PRIMARY KEY); CREATE TABLE c (x MEDIUMINT, FOREIGN KEY (x) REFERENCES p (d))",
        "CREATE TABLE p (t DATETIME PRIMARY KEY); CREATE TABLE c (x DECIMAL(10,2), FOREIGN KEY (x) REFERENCES p (t))",
        // A reference over DECIMALs, which the plan carries in neither dialect.
        "CREATE TABLE p (d DECIMAL(10,2) PRIMARY KEY); CREATE TABLE c (x DECIMAL(10,2), FOREIGN KEY (x) REFERENCES p (d))",
        // MySQL ignores a REFERENCES on a column, even to a table that is not there.
        "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (x INT REFERENCES p (id))",
        "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE c (x INT REFERENCES nowhere (id))",
    ] {
        assert!(references(&mysql_plan(ddl)).iter().all(Value::is_null), "{ddl}: a FOREIGN KEY reached the plan");
    }
    // What MySQL rejects.
    let p = "CREATE TABLE p (id INT PRIMARY KEY, k INT, KEY (k)); CREATE TABLE r (a INT, b INT, PRIMARY KEY (a, b));";
    for (ddl, fragment) in [
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES q (id)); CREATE TABLE q (id INT PRIMARY KEY)", "not created before it"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES P (id))", "not created before it"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES other.p (id))", "a table named with its database"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES p (id) NOT ENFORCED)", "... NOT ENFORCED"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES p (id) ENFORCED)", "... ENFORCED"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES p (id) DEFERRABLE)", "... DEFERRABLE"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (z) REFERENCES p (id))", "a column the table does not have"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x, X) REFERENCES r (a, b))", "the column x twice"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES p (nope))", "a column that table does not have"),
        ("CREATE TABLE c (x INT, y INT, FOREIGN KEY (x, y) REFERENCES p (id))", "over 2 columns, referencing 1"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES p (k))", "not the columns of one of its PRIMARY KEY and UNIQUE keys"),
        ("CREATE TABLE c (x INT, y INT, FOREIGN KEY (x, y) REFERENCES r (b, a))", "not the columns of one of its"),
        ("CREATE TABLE c (x INT, FOREIGN KEY (x) REFERENCES r (a))", "not the columns of one of its"),
        ("CREATE TABLE c (id INT PRIMARY KEY, FOREIGN KEY (id) REFERENCES c (id))", "references its own columns"),
        ("CREATE TABLE c (x BIGINT, FOREIGN KEY (x) REFERENCES p (id))", "(3780)"),
        ("CREATE TABLE c (x VARCHAR(9), FOREIGN KEY (x) REFERENCES p (id))", "(3780)"),
        ("CREATE TABLE q (d DATE PRIMARY KEY); CREATE TABLE c (x DATETIME, FOREIGN KEY (x) REFERENCES q (d))", "(3780)"),
        ("CREATE TABLE q (s VARCHAR(9) PRIMARY KEY); CREATE TABLE c (x TEXT, FOREIGN KEY (x) REFERENCES q (s))", "(1170)"),
        ("CREATE TABLE c (x INT NOT NULL, FOREIGN KEY (x) REFERENCES p (id) ON DELETE SET NULL)", "sets NULL in a NOT NULL column"),
        ("CREATE TABLE c (x INT PRIMARY KEY, FOREIGN KEY (x) REFERENCES p (id) ON UPDATE SET NULL)", "sets NULL in a NOT NULL column"),
        (
            "CREATE TABLE c (x INT, CONSTRAINT k FOREIGN KEY (x) REFERENCES p (id)); \
             CREATE TABLE d (x INT, CONSTRAINT K FOREIGN KEY (x) REFERENCES p (id))",
            "a second FOREIGN KEY named K",
        ),
        // MySQL numbers the keys it names, one with none, from 1 in each table.
        (
            "CREATE TABLE c (x INT, y INT, CONSTRAINT c_ibfk_2 FOREIGN KEY (x) REFERENCES p (id), \
             FOREIGN KEY (y) REFERENCES p (id), FOREIGN KEY (y) REFERENCES p (id))",
            "a second FOREIGN KEY named c_ibfk_2",
        ),
        (
            "CREATE TABLE c (x INT, CONSTRAINT abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcde \
             FOREIGN KEY (x) REFERENCES p (id))",
            "a name longer than 64 characters",
        ),
    ] {
        match mysql_over(&format!("{p} {ddl};"), q.0, q.1) {
            Ok(_) => panic!("lowered, and should have been refused: {ddl}"),
            Err(FrontendError::Unsupported(why)) => {
                assert!(why.contains(fragment), "{ddl}\n  refused for: {why}\n  expected to say: {fragment}")
            }
            Err(e) => panic!("{ddl}\n  refused as another kind than unsupported: {e}"),
        }
    }
    // Two keys named apart, and the keys MySQL names, in each table.
    let plan = mysql_plan(
        "CREATE TABLE p (id INT PRIMARY KEY); \
         CREATE TABLE c (x INT, y INT, CONSTRAINT c_ibfk_5 FOREIGN KEY (x) REFERENCES p (id), FOREIGN KEY (y) REFERENCES p (id))",
    );
    assert!(references(&plan).iter().any(|r| r.as_array().is_some_and(|r| r.len() == 2)), "{plan}");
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

/// What each column of a MySQL table holds is said in the plan (#470), and an integer's width is
/// the one MySQL declares: the text the catalog reads says `INT` of every integer type, and a
/// `TINYINT` holds no 128 where a `BIGINT` holds 2^40. `DECIMAL` is MySQL's `DECIMAL(10,0)`.
#[test]
fn a_mysql_column_holds_what_its_own_type_does() {
    let limits = |ty: &str| -> Value {
        let ddl = format!("CREATE TABLE t (id INT PRIMARY KEY, c {ty});");
        let plan = mysql_over(&ddl, "SELECT id FROM t", "SELECT id FROM t WHERE TRUE").unwrap_or_else(|e| panic!("{ty}: {e}"));
        let t = plan["schemas"].as_array().unwrap().iter().find(|s| s["name"] == "t").expect("t");
        let limits = t["limits"].as_array().cloned().unwrap_or_default();
        assert_eq!(limits.first(), Some(&serde_json::json!({ "column": 0, "bits": 32 })), "{ty}");
        limits.into_iter().find(|l| l["column"] == 1).unwrap_or(Value::Null)
    };
    use serde_json::json;
    for (ty, expected) in [
        ("TINYINT", json!({ "column": 1, "bits": 8 })),
        ("SMALLINT", json!({ "column": 1, "bits": 16 })),
        ("MEDIUMINT", json!({ "column": 1, "bits": 24 })),
        ("INT", json!({ "column": 1, "bits": 32 })),
        ("INTEGER", json!({ "column": 1, "bits": 32 })),
        ("BIGINT", json!({ "column": 1, "bits": 64 })),
        ("DECIMAL", json!({ "column": 1, "numeric": [10, 0] })),
        ("DECIMAL(5)", json!({ "column": 1, "numeric": [5, 0] })),
        ("DECIMAL(8,2)", json!({ "column": 1, "numeric": [8, 2] })),
        ("NUMERIC(8,2)", json!({ "column": 1, "numeric": [8, 2] })),
        ("VARCHAR(4)", json!({ "column": 1, "length": 4 })),
        // A TEXT is held to a count of bytes, which no limit of the plan's says.
        ("TEXT", Value::Null),
        ("DATE", Value::Null),
    ] {
        assert_eq!(limits(ty), expected, "{ty}");
    }
}
