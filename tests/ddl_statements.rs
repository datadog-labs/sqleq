// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! What follows a `CREATE TABLE` in the DDL is read, in order, unique indexes included (issue #92).
//!
//! The catalog used to read `CREATE TABLE` and nothing after it, so an `ALTER TABLE` that dropped a
//! key, a `NOT NULL` or a column, or gave a column a sequence default, was not seen, and every axis
//! proved pairs over the table as it had been created. Each test reads one DDL as a pair file and as
//! raw DDL and expects one answer, except the last few: only raw DDL is parsed a statement at a
//! time, so only it has statements the parser rejects. They do not run a prover.

use serde_json::{json, Value};
use sqleq::{lower_with, lower_with_ddl, CatalogSource, FrontendError, Result};

/// The pair `q0`/`q1` over `ddl`, lowered from a pair file and from raw DDL.
fn both(ddl: &str, q0: &str, q1: &str) -> [Result<Value>; 2] {
    [
        lower_with(&format!("{ddl}\n{q0};\n{q1};"), CatalogSource::Declared),
        lower_with_ddl(&format!("{q0};\n{q1};"), ddl, CatalogSource::Declared),
    ]
}

fn lowered(ddl: &str, q0: &str, q1: &str) -> [Value; 2] {
    both(ddl, q0, q1).map(|r| r.unwrap_or_else(|e| panic!("expected Ok, got {e}\n{ddl}\n{q0}\n{q1}")))
}

fn expect_refusal(r: Result<Value>, needle: &str, ddl: &str) {
    match r {
        Err(FrontendError::Unsupported(m) | FrontendError::Schema(m)) => {
            assert!(m.contains(needle), "refused for {m:?}, expected {needle:?}\n{ddl}")
        }
        Err(e) => panic!("expected a refusal mentioning {needle:?}, got {e}\n{ddl}"),
        Ok(_) => panic!("expected a refusal mentioning {needle:?}, but it lowered\n{ddl}"),
    }
}

fn refused(ddl: &str, q0: &str, q1: &str, needle: &str) {
    for r in both(ddl, q0, q1) {
        expect_refusal(r, needle, ddl);
    }
}

/// The schema of table `name` in a lowered pair.
fn schema<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["schemas"].as_array().unwrap().iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("no {name}: {v}"))
}

/// The keys and the nullability `ddl` gives table `t`, read both ways off a pair over `t(id, a)`.
fn keys_and_nullable(ddl: &str) -> (Value, Value) {
    let [a, b] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    let read = |v: &Value| (schema(v, "t")["key"].clone(), schema(v, "t")["nullable"].clone());
    assert_eq!(read(&a), read(&b), "the two inputs disagree\n{ddl}");
    read(&a)
}

const INSERT: [&str; 2] = ["INSERT INTO t (a) VALUES (1), (2)", "INSERT INTO t (a) VALUES (2), (1)"];
const VOLATILE: &str = "whose default is not a function of the row";
const UNREAD: &str = "declared, but its columns are not read";

#[test]
fn alter_table_adds_a_key_and_a_not_null() {
    let ddl = "CREATE TABLE t (id integer, a integer); ALTER TABLE t ADD PRIMARY KEY (id);";
    assert_eq!(keys_and_nullable(ddl), (json!([[0]]), json!([false, true])));
    let ddl = "CREATE TABLE t (id integer NOT NULL, a integer); \
               ALTER TABLE ONLY public.t ADD CONSTRAINT t_id UNIQUE (id); \
               ALTER TABLE t ALTER COLUMN a SET NOT NULL;";
    assert_eq!(keys_and_nullable(ddl), (json!([[0]]), json!([false, false])));
}

#[test]
fn a_later_statement_undoes_an_earlier_one() {
    let ddl = "CREATE TABLE t (id integer, a integer NOT NULL, CONSTRAINT t_pk PRIMARY KEY (id)); \
               ALTER TABLE t DROP CONSTRAINT t_pk; ALTER TABLE t ALTER COLUMN a DROP NOT NULL;";
    assert_eq!(keys_and_nullable(ddl), (json!([]), json!([true, true])), "the key's NOT NULL goes with it");
    let ddl = "CREATE TABLE t (id integer NOT NULL CONSTRAINT t_pk PRIMARY KEY, a integer); \
               ALTER TABLE t DROP CONSTRAINT t_pk;";
    assert_eq!(keys_and_nullable(ddl), (json!([]), json!([false, true])), "a NOT NULL of its own stays");
    let ddl = "CREATE TABLE t (id integer NOT NULL, a integer); \
               ALTER TABLE t ADD CONSTRAINT k UNIQUE (id); ALTER TABLE t RENAME CONSTRAINT k TO j; \
               ALTER TABLE t DROP CONSTRAINT j;";
    assert_eq!(keys_and_nullable(ddl), (json!([]), json!([false, true])));
}

#[test]
fn a_statement_a_rollback_undid_is_not_read() {
    // #349. A key added in a transaction that was rolled back is not one the table has.
    let table = "CREATE TABLE t (id integer NOT NULL, a integer)";
    let add = "ALTER TABLE t ADD PRIMARY KEY (id)";
    let key = |ddl: String| keys_and_nullable(&ddl).0;
    for undone in [
        format!("BEGIN; {add}; ROLLBACK"),
        format!("START TRANSACTION; {add}; ROLLBACK"),
        format!("BEGIN; {add}; ABORT"),
        format!("BEGIN ISOLATION LEVEL SERIALIZABLE; {add}; ROLLBACK"),
        format!("BEGIN; {add}; ROLLBACK AND CHAIN; COMMIT"),
        "BEGIN; CREATE UNIQUE INDEX i ON t (id); ROLLBACK".into(),
        // To a savepoint: by either spelling, to the last of a name, and past one released since.
        format!("BEGIN; SAVEPOINT s; {add}; ROLLBACK TO SAVEPOINT s; COMMIT"),
        format!("BEGIN; SAVEPOINT s; {add}; ROLLBACK TO s; COMMIT"),
        format!("BEGIN; SAVEPOINT s; SAVEPOINT s; {add}; ROLLBACK TO s; COMMIT"),
        format!("BEGIN; SAVEPOINT s; SAVEPOINT r; {add}; RELEASE SAVEPOINT r; ROLLBACK TO s; COMMIT"),
        // A second `BEGIN` opens no second transaction.
        format!("BEGIN; BEGIN; {add}; ROLLBACK"),
    ] {
        assert_eq!(key(format!("{table}; {undone};")), json!([]), "{undone}");
    }
    // The table made again in a transaction that was rolled back is the one made before it.
    assert_eq!(
        key(format!("{table}; BEGIN; DROP TABLE t; CREATE TABLE t (id integer PRIMARY KEY, a integer); ROLLBACK;")),
        json!([])
    );
    // What a transaction keeps is read.
    for kept in [
        format!("BEGIN; {add}; COMMIT"),
        format!("START TRANSACTION; {add}; END"),
        format!("BEGIN; SAVEPOINT s; {add}; RELEASE SAVEPOINT s; COMMIT"),
        format!("BEGIN; {add}; COMMIT AND CHAIN; ALTER TABLE t ALTER COLUMN id DROP NOT NULL; ROLLBACK"),
        // A transaction the DDL leaves open is what the session that ran it reads.
        format!("BEGIN; {add}"),
        // Outside a transaction a `ROLLBACK` undoes nothing, and a `SAVEPOINT` marks nothing.
        format!("{add}; ROLLBACK"),
        format!("SAVEPOINT s; {add}; ROLLBACK TO s"),
    ] {
        assert_eq!(key(format!("{table}; {kept};")), json!([[0]]), "{kept}");
    }
    // Only what follows the savepoint is undone: the key stays, the `NOT NULL` goes.
    let ddl = format!("{table}; BEGIN; {add}; SAVEPOINT s; ALTER TABLE t ALTER COLUMN a SET NOT NULL; ROLLBACK TO s; COMMIT;");
    assert_eq!(keys_and_nullable(&ddl), (json!([[0]]), json!([false, true])));
    // A drop that was rolled back leaves the key, as it does in Postgres.
    let ddl = "CREATE TABLE t (id integer, a integer, CONSTRAINT k PRIMARY KEY (id)); \
               BEGIN; ALTER TABLE t DROP CONSTRAINT k; ROLLBACK;";
    assert_eq!(keys_and_nullable(ddl).0, json!([[0]]));
}

#[test]
fn a_transaction_the_reader_cannot_follow_leaves_every_table_unread() {
    let table = "CREATE TABLE t (id integer NOT NULL, a integer)";
    let add = "ALTER TABLE t ADD PRIMARY KEY (id)";
    let q = ["SELECT id FROM t", "SELECT id FROM t WHERE a > 1"];
    // A savepoint the transaction does not have: Postgres aborts the transaction there.
    for lost in ["ROLLBACK TO nosuch", "RELEASE SAVEPOINT nosuch"] {
        refused(&format!("{table}; BEGIN; {add}; {lost}; COMMIT;"), q[0], q[1], UNREAD);
    }
    // In a pair file the pair may stand inside the transaction: it ran before the `ROLLBACK`,
    // against the key the `ROLLBACK` then undid.
    let file = format!("{table}; BEGIN; {add}; {}; {}; ROLLBACK;", q[0], q[1]);
    expect_refusal(lower_with(&file, CatalogSource::Declared), UNREAD, &file);
    // In raw DDL, which is parsed a statement at a time: a two-phase transaction, which the parser
    // rejects, and whose outcome a later statement decides.
    let ddl = format!("{table}; BEGIN; {add}; PREPARE TRANSACTION 'x'; ROLLBACK PREPARED 'x';");
    expect_refusal(raw(&ddl, q[0], q[1]), UNREAD, &ddl);
    // A `BEGIN` the parser rejects still opens a transaction.
    let ddl = format!("{table}; BEGIN NOT DEFERRABLE, READ WRITE, NO SUCH MODE; {add}; ROLLBACK;");
    assert_eq!(schema(&raw(&ddl, q[0], q[1]).unwrap(), "t")["key"], json!([]));
}

#[test]
fn a_constraint_name_the_reader_does_not_know_takes_every_key_and_not_null() {
    let ddl = "CREATE TABLE t (id integer PRIMARY KEY, a integer NOT NULL UNIQUE, CONSTRAINT c CHECK (a > 0))";
    assert_eq!(keys_and_nullable(&format!("{ddl}; ALTER TABLE t DROP CONSTRAINT c;")).0, json!([[0], [1]]));
    // `t_pkey` is the name Postgres gave the unnamed key; from Postgres 18 a NOT NULL has one too.
    assert_eq!(
        keys_and_nullable(&format!("{ddl}; ALTER TABLE t DROP CONSTRAINT t_pkey;")),
        (json!([]), json!([true, true]))
    );
}

#[test]
fn the_key_declarations_of_one_create_table_that_are_one_index_are_one_key() {
    // #345. Postgres makes one constraint of the declarations of one `CREATE TABLE` that would be
    // the same index: a primary key if one of them is, named as the primary key is, or else by the
    // first name among them. Dropping that one name leaves no key. Each row is what Postgres 17
    // makes of the declarations, and the name it gives the one constraint.
    let table = |declared: &str| format!("CREATE TABLE t (id integer NOT NULL, a integer, {declared})");
    let no_key = |ddl: String| assert_eq!(keys_and_nullable(&ddl).0, json!([]), "{ddl}");
    for (declared, name) in [
        ("CONSTRAINT u UNIQUE (id), PRIMARY KEY (id)", "u"),
        ("PRIMARY KEY (id), CONSTRAINT u UNIQUE (id)", "u"),
        ("CONSTRAINT pk PRIMARY KEY (id), CONSTRAINT u UNIQUE (id)", "pk"),
        ("CONSTRAINT u1 UNIQUE (id), CONSTRAINT u2 UNIQUE (id)", "u1"),
        ("UNIQUE (id), CONSTRAINT w UNIQUE (id), CONSTRAINT x UNIQUE (id)", "w"),
    ] {
        no_key(format!("{}; ALTER TABLE t DROP CONSTRAINT {name};", table(declared)));
        // It is renamed as one, too.
        no_key(format!(
            "{}; ALTER TABLE t RENAME CONSTRAINT {name} TO v; ALTER TABLE t DROP CONSTRAINT v;",
            table(declared)
        ));
    }
    // A column's own constraints fold with each other and with the table's.
    no_key(
        "CREATE TABLE t (id integer NOT NULL UNIQUE, a integer, CONSTRAINT u2 UNIQUE (id)); \
         ALTER TABLE t DROP CONSTRAINT u2;"
            .into(),
    );
    no_key(
        "CREATE TABLE t (id integer CONSTRAINT x UNIQUE CONSTRAINT y PRIMARY KEY, a integer, CONSTRAINT z UNIQUE (id)); \
         ALTER TABLE t DROP CONSTRAINT y;"
            .into(),
    );
    // A name Postgres folded away is one the reader does not know, which takes every key and
    // `NOT NULL`. So does either name where a column's and the table's are both named, and which
    // was written first is not known.
    for ddl in [
        format!("{}; ALTER TABLE t DROP CONSTRAINT u;", table("CONSTRAINT pk PRIMARY KEY (id), CONSTRAINT u UNIQUE (id)")),
        "CREATE TABLE t (id integer NOT NULL CONSTRAINT x UNIQUE, a integer, CONSTRAINT z UNIQUE (id)); \
         ALTER TABLE t DROP CONSTRAINT x;"
            .into(),
    ] {
        assert_eq!(keys_and_nullable(&ddl), (json!([]), json!([true, true])), "{ddl}");
    }
    // Not folded: declarations that differ in column order or in deferrability, and the keys of
    // an `ALTER TABLE`, each of which Postgres makes an index for.
    let key = |ddl: String| assert_eq!(keys_and_nullable(&ddl).0, json!([[0]]), "{ddl}");
    key(format!("{}; ALTER TABLE t DROP CONSTRAINT d;", table("CONSTRAINT d UNIQUE (id) DEFERRABLE, CONSTRAINT u UNIQUE (id)")));
    key(format!("{}; ALTER TABLE t ADD CONSTRAINT u UNIQUE (id); ALTER TABLE t DROP CONSTRAINT u;", table("PRIMARY KEY (id)")));
    key("CREATE TABLE t (id integer NOT NULL, a integer); \
         ALTER TABLE t ADD CONSTRAINT u UNIQUE (id), ADD PRIMARY KEY (id); ALTER TABLE t DROP CONSTRAINT u;"
        .into());
    let ddl = "CREATE TABLE t (id integer NOT NULL, a integer NOT NULL, CONSTRAINT u UNIQUE (id, a), PRIMARY KEY (a, id)); \
               ALTER TABLE t DROP CONSTRAINT u;";
    assert_eq!(keys_and_nullable(ddl).0, json!([[1, 0]]));
}

#[test]
fn a_default_set_after_create_table_reaches_the_insert_reduction() {
    let table = "CREATE SEQUENCE s; CREATE TABLE t (id integer NOT NULL, a integer)";
    let [q0, q1] = INSERT;
    refused(&format!("{table}; ALTER TABLE t ALTER COLUMN id SET DEFAULT nextval('s');"), q0, q1, VOLATILE);
    refused(&format!("{table}; ALTER TABLE t ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY;"), q0, q1, VOLATILE);
    lowered(
        &format!(
            "{table}; ALTER TABLE t ALTER COLUMN id SET DEFAULT nextval('s'); \
             ALTER TABLE t ALTER COLUMN id DROP DEFAULT;"
        ),
        q0,
        q1,
    );
    lowered("CREATE TABLE t (id serial, a integer); ALTER TABLE t ALTER COLUMN id SET DEFAULT 0;", q0, q1);
    refused(r#"CREATE TABLE t ("id" "serial", a integer);"#, q0, q1, VOLATILE);
}

#[test]
fn a_domain_default_is_a_default_of_its_columns() {
    let domain = "CREATE SEQUENCE s; CREATE DOMAIN d AS integer DEFAULT nextval('s'); CREATE DOMAIN e AS d";
    let [q0, q1] = INSERT;
    refused(&format!("{domain}; CREATE TABLE t (id d, a integer);"), q0, q1, VOLATILE);
    refused(&format!("{domain}; CREATE TABLE t (id e, a integer);"), q0, q1, VOLATILE);
    // A column's own default is the one it takes, and dropping it gives it the domain's again.
    lowered(&format!("{domain}; CREATE TABLE t (id d DEFAULT 0, a integer);"), q0, q1);
    refused(
        &format!("{domain}; CREATE TABLE t (id d DEFAULT 0, a integer); ALTER TABLE t ALTER COLUMN id DROP DEFAULT;"),
        q0,
        q1,
        VOLATILE,
    );
    lowered("CREATE DOMAIN d AS integer DEFAULT 0; CREATE TABLE t (id d, a integer);", q0, q1);
}

#[test]
fn an_operation_that_changes_the_columns_leaves_the_table_unread() {
    let table = "CREATE TABLE t (id integer PRIMARY KEY, a integer)";
    for op in [
        "ADD COLUMN b integer",
        "DROP COLUMN a",
        "RENAME COLUMN a TO b",
        "ALTER COLUMN a TYPE bigint",
        "ALTER COLUMN nosuch DROP NOT NULL",
        "ADD COLUMN b integer, OWNER TO u",
    ] {
        refused(&format!("{table}; ALTER TABLE t {op};"), "SELECT id FROM t", "SELECT id FROM t WHERE a > 1", UNREAD);
    }
    // A rename keys the table on its new name, in its schema.
    let ddl = "CREATE TABLE s.t (id integer PRIMARY KEY, a integer); ALTER TABLE s.t RENAME TO u;";
    for v in lowered(ddl, "SELECT id FROM s.u", "SELECT id FROM s.u WHERE a > 1") {
        assert_eq!(schema(&v, "s.u")["key"], json!([[0]]));
    }
    refused(ddl, "SELECT id FROM s.t", "SELECT id FROM s.t WHERE a > 1", "unknown table");
}

#[test]
fn an_operation_that_changes_nothing_read_changes_nothing() {
    let ddl = "CREATE TABLE t (id integer PRIMARY KEY, a integer); \
               ALTER TABLE t OWNER TO u; ALTER TABLE t ENABLE TRIGGER x; ALTER TABLE t REPLICA IDENTITY FULL;";
    assert_eq!(keys_and_nullable(ddl), (json!([[0]]), json!([false, true])));
}

#[test]
fn an_alter_table_whose_table_does_not_resolve_leaves_each_of_its_name_unread() {
    let ddl = "CREATE TABLE a.t (id integer PRIMARY KEY, a integer); CREATE TABLE b.t (id integer PRIMARY KEY, a integer)";
    let q = ["SELECT id FROM a.t", "SELECT id FROM a.t WHERE a > 1"];
    refused(&format!("{ddl}; ALTER TABLE t DROP CONSTRAINT t_pkey;"), q[0], q[1], UNREAD);
    // Unless it only adds facts, which it does to no table.
    for v in lowered(&format!("{ddl}; ALTER TABLE t ALTER COLUMN a SET NOT NULL;"), q[0], q[1]) {
        assert_eq!(schema(&v, "a.t")["nullable"], json!([false, true]));
    }
}

#[test]
fn drop_table_and_drop_view_drop_the_relation() {
    let ddl = "CREATE TABLE t (id integer PRIMARY KEY, a integer); DROP TABLE t; CREATE TABLE t (id integer, a integer);";
    assert_eq!(keys_and_nullable(ddl), (json!([]), json!([true, true])));
    let ddl = "CREATE TABLE s.t (id integer PRIMARY KEY, a integer); CREATE VIEW t AS SELECT 1 AS id, 2 AS a; DROP VIEW t;";
    for v in lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1") {
        assert_eq!(schema(&v, "s.t")["key"], json!([[0]]));
    }
}

#[test]
fn a_view_or_a_table_without_its_columns_takes_its_name_from_another_schemas() {
    let q = ["SELECT DISTINCT id FROM t", "SELECT id FROM t"];
    for unread in [
        "CREATE VIEW t AS SELECT 1 AS id",
        "CREATE TABLE o (id integer); CREATE TABLE t (LIKE o)",
        "CREATE TABLE o (id integer); CREATE TABLE t (x integer, LIKE o)",
        "CREATE TABLE o (id integer); CREATE TABLE t AS SELECT id FROM o",
    ] {
        let ddl = format!("CREATE TABLE s.t (id integer PRIMARY KEY); {unread};");
        refused(&ddl, q[0], q[1], UNREAD);
        // A qualified reference still reads the qualified table.
        lowered(&ddl, "SELECT DISTINCT id FROM s.t", "SELECT id FROM s.t");
    }
}

#[test]
fn a_table_another_inherits_from_keeps_no_key_and_the_inheriting_one_is_unread() {
    let ddl = "CREATE TABLE p (id integer PRIMARY KEY, a integer NOT NULL); CREATE TABLE c (x integer) INHERITS (p);";
    for v in lowered(ddl, "SELECT id FROM p", "SELECT id FROM p WHERE a > 1") {
        assert_eq!(schema(&v, "p")["key"], json!([]));
        assert_eq!(schema(&v, "p")["nullable"], json!([true, true]));
    }
    refused(ddl, "SELECT x FROM c", "SELECT x FROM c WHERE x > 1", UNREAD);
}

#[test]
fn inherit_is_read_wherever_an_alter_table_writes_it() {
    // #347. `INHERIT` is about the parent, whose scans read the altered table's rows from then on.
    // So the parent keeps no key and no `NOT NULL` whatever else the statement does, and whatever
    // the reader makes of the table that inherits.
    let parent = "CREATE TABLE p (id integer PRIMARY KEY, a integer NOT NULL)";
    let plain = "CREATE TABLE c (id integer NOT NULL, a integer NOT NULL)";
    let q = ["SELECT id FROM p", "SELECT id FROM p WHERE a > 1"];
    let keyless = |ddl: &str, table: &str| {
        for v in lowered(ddl, q[0], q[1]) {
            assert_eq!(schema(&v, table)["key"], json!([]), "{table} in\n{ddl}");
            assert_eq!(schema(&v, table)["nullable"], json!([true, true]), "{table} in\n{ddl}");
        }
    };
    for alter in [
        "ALTER TABLE c INHERIT p",
        // With another operation, on either side of it.
        "ALTER TABLE c INHERIT p, ALTER COLUMN id SET NOT NULL",
        "ALTER TABLE c ALTER COLUMN id SET NOT NULL, INHERIT p",
        "ALTER TABLE ONLY c INHERIT p, ALTER COLUMN id SET NOT NULL",
        // After an operation that left `c` unread.
        "ALTER TABLE c ADD COLUMN x integer; ALTER TABLE c INHERIT p",
    ] {
        keyless(&format!("{parent}; {plain}; {alter};"), "p");
    }
    // A table whose columns were never read: made from another table, from a query, as another
    // table's child, or as a foreign table.
    for child in [
        "CREATE TABLE c (LIKE p)",
        "CREATE TABLE c AS SELECT 1 AS id, 2 AS a",
        "CREATE TABLE o (id integer NOT NULL, a integer NOT NULL); CREATE TABLE c () INHERITS (o)",
        "CREATE FOREIGN TABLE c (id integer NOT NULL, a integer NOT NULL) SERVER s",
    ] {
        keyless(&format!("{parent}; {child}; ALTER TABLE c INHERIT p;"), "p");
    }
    let foreign = "CREATE FOREIGN TABLE c (id integer NOT NULL, a integer NOT NULL) SERVER s";
    keyless(&format!("{parent}; {foreign}; ALTER FOREIGN TABLE c INHERIT p;"), "p");
    // Two parents in one statement: both.
    let other = "CREATE TABLE r (id integer PRIMARY KEY, a integer NOT NULL)";
    let ddl = format!("{parent}; {other}; {plain}; ALTER TABLE c INHERIT r, INHERIT p;");
    keyless(&ddl, "p");
    for v in lowered(&ddl, "SELECT id FROM r", "SELECT id FROM r WHERE a > 1") {
        assert_eq!(schema(&v, "r")["key"], json!([]));
    }
    // Controls: `NO INHERIT` adds no child, and an operation on another table leaves `p` alone.
    for alter in ["ALTER TABLE c NO INHERIT o", "ALTER TABLE c ADD COLUMN x integer, ALTER COLUMN id SET NOT NULL"] {
        for v in lowered(&format!("{parent}; {plain}; {alter};"), q[0], q[1]) {
            assert_eq!(schema(&v, "p")["key"], json!([[0]]), "{alter}");
        }
    }
}

#[test]
fn a_rename_is_followed_for_a_table_whose_columns_are_not_read() {
    // The table keeps its place under its new name. Left under the old one, it would leave the new
    // name to another schema's table, which a bare reference would then read.
    let ddl = "CREATE TABLE q (id integer, a integer); ALTER TABLE q ADD COLUMN x integer; \
               ALTER TABLE q RENAME TO t; CREATE TABLE s.t (id integer PRIMARY KEY, a integer);";
    refused(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1", UNREAD);
    // And the old name is free again.
    let ddl = "CREATE TABLE q (id integer, a integer); ALTER TABLE q ADD COLUMN x integer; \
               ALTER TABLE q RENAME TO r; CREATE TABLE t (id integer PRIMARY KEY, a integer);";
    assert_eq!(keys_and_nullable(ddl).0, json!([[0]]));
}

#[test]
fn a_temporary_relation_beside_another_of_its_name_leaves_the_name_unread() {
    // #350. Postgres keeps a temporary relation beside a relation of its name that is not, and a
    // bare name reads the temporary one in the session that made it. The reader cannot say which
    // session a query runs in, nor which of the two a later statement is about: neither is read.
    let keyed = "CREATE TABLE t (id integer PRIMARY KEY, a integer)";
    let cols = "(id integer, a integer)";
    let query = "AS SELECT 1 AS id, 2 AS a";
    let q = ["SELECT id FROM t", "SELECT id FROM t WHERE a > 1"];
    let shadowed = |ddl: String| {
        for r in both(&ddl, q[0], q[1]) {
            match r {
                // Two tables that both stand are refused as two tables of one name always were.
                Err(FrontendError::Unsupported(m) | FrontendError::Schema(m)) => {
                    assert!(m.contains(UNREAD) || m.contains("two tables named t"), "refused for {m:?}\n{ddl}")
                }
                other => panic!("expected a refusal, got {other:?}\n{ddl}"),
            }
        }
    };
    for ddl in [
        // Made under the temporary schema, after the table: a table, a view, a table from a query.
        format!("{keyed}; CREATE TABLE pg_temp.t {cols};"),
        format!("{keyed}; CREATE TEMPORARY TABLE pg_temp.t {cols};"),
        format!("{keyed}; CREATE TABLE pg_temp_3.t {cols};"),
        format!("{keyed}; CREATE VIEW pg_temp.t {query};"),
        format!("{keyed}; CREATE TABLE pg_temp.t {query};"),
        // Made temporary by the statement's own word.
        format!("{keyed}; CREATE TEMP TABLE t {cols};"),
        format!("{keyed}; CREATE TEMP VIEW t {query};"),
        format!("{keyed}; CREATE TEMP TABLE t {query};"),
        // `IF NOT EXISTS` looks among the temporary relations, and finds none.
        format!("{keyed}; CREATE TEMP TABLE IF NOT EXISTS t {cols};"),
        // The temporary one first.
        format!("CREATE TABLE pg_temp.t {cols}; {keyed};"),
        format!("CREATE TEMP TABLE t {query}; {keyed};"),
        format!("CREATE VIEW pg_temp.t {query}; {keyed};"),
        // A view over a temporary table is temporary, whatever its statement says.
        format!("CREATE TEMP TABLE o {cols}; CREATE VIEW t AS SELECT id, a FROM o; {keyed};"),
        // Whatever a later statement drops or renames: Postgres drops the temporary one, and the
        // reader does not know which of the two it has left.
        format!("CREATE TABLE t {cols}; CREATE TEMP TABLE t (id integer PRIMARY KEY, a integer); DROP TABLE t;"),
        format!("{keyed}; CREATE TEMP TABLE t {cols}; DROP TABLE t;"),
        format!("{keyed}; CREATE TEMP TABLE t {cols}; ALTER TABLE t RENAME TO u;"),
        format!("{keyed}; CREATE TEMP TABLE t {cols}; DROP TABLE t; CREATE TEMP TABLE t {cols}; DROP TABLE t;"),
        // A temporary table renamed onto the table's name.
        format!("{keyed}; CREATE TEMP TABLE u {query}; ALTER TABLE u RENAME TO t;"),
    ] {
        shadowed(ddl);
    }
    // The other name of a rename out of such a pair is not read either.
    let ddl = format!("{keyed}; CREATE TEMP TABLE t {cols}; ALTER TABLE t RENAME TO u;");
    refused(&ddl, "SELECT id FROM u", "SELECT id FROM u WHERE a > 1", UNREAD);

    // A temporary table alone is read by its bare name, however it was made temporary, and a
    // statement about `pg_temp.t` is about it.
    for ddl in [
        "CREATE TEMP TABLE t (id integer PRIMARY KEY, a integer);",
        "CREATE TABLE pg_temp.t (id integer PRIMARY KEY, a integer);",
        "CREATE TEMP TABLE t (id integer NOT NULL, a integer); ALTER TABLE pg_temp.t ADD PRIMARY KEY (id);",
        "CREATE TEMP TABLE t (id integer PRIMARY KEY, a integer); CREATE TEMP TABLE IF NOT EXISTS t (id integer, a integer);",
    ] {
        assert_eq!(keys_and_nullable(ddl).0, json!([[0]]), "{ddl}");
    }
    // Beside a table declared under its schema the two have two paths, and each is read: the bare
    // name is the temporary table, as it is to Postgres.
    let ddl = "CREATE TABLE public.t (id integer PRIMARY KEY, a integer); CREATE TEMP TABLE t (id integer, a integer);";
    assert_eq!(keys_and_nullable(ddl).0, json!([]));
    for v in lowered(ddl, "SELECT id FROM public.t", "SELECT id FROM public.t WHERE a > 1") {
        assert_eq!(schema(&v, "public.t")["key"], json!([[0]]));
    }
    // Not two relations: a table made again after its drop, `IF NOT EXISTS` over the table, and a
    // table made where a relation stood whose drop the reader does not follow.
    for ddl in [
        "CREATE TABLE t (id integer, a integer); DROP TABLE t; CREATE TABLE t (id integer PRIMARY KEY, a integer);",
        "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE IF NOT EXISTS t (id integer, a integer);",
        "CREATE FOREIGN TABLE t (id integer) SERVER s; DROP FOREIGN TABLE t; CREATE TABLE t (id integer PRIMARY KEY, a integer);",
    ] {
        assert_eq!(keys_and_nullable(ddl).0, json!([[0]]), "{ddl}");
    }
}

#[test]
fn after_a_search_path_is_set_a_name_several_relations_answer_to_is_no_ones() {
    // #351. Postgres looks a bare name up along the search path. Once the DDL has set one, the
    // reader's own order (the table declared bare, then `public`'s) says nothing: a bare `t` is
    // `s.t` under `s, public`.
    let two = "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE s.t (id integer, a integer)";
    let q = ["SELECT id FROM t", "SELECT id FROM t WHERE a > 1"];
    let qs = ["SELECT id FROM s.t", "SELECT id FROM s.t WHERE a > 1"];
    for set in [
        "SET search_path = s, public",
        "SET search_path TO s, public",
        "SET SESSION search_path = s, public",
        "SET LOCAL search_path = s, public",
        // The path starts with the schema named after the user.
        "SET ROLE s",
        "SET SESSION AUTHORIZATION s",
    ] {
        let ddl = format!("{two}; {set};");
        refused(&ddl, q[0], q[1], UNREAD);
        // Written with its schema, each is still the table it is.
        for v in lowered(&ddl, qs[0], qs[1]) {
            assert_eq!(schema(&v, "s.t")["key"], json!([]), "{set}");
        }
    }
    // The DDL's own statements look names up along the path too. After the `SET`, the key goes to
    // `s.t`: the reader gives it to neither, and a bare `t` stays no one's when the path is set back.
    let pair = "CREATE TABLE t (id integer NOT NULL, a integer); CREATE TABLE s.t (id integer NOT NULL, a integer)";
    for keyed in ["ALTER TABLE t ADD PRIMARY KEY (id)", "CREATE UNIQUE INDEX i ON t (id)"] {
        let ddl = format!("{pair}; SET search_path = s, public; {keyed}; SET search_path = public;");
        refused(&ddl, q[0], q[1], UNREAD);
        for v in lowered(&ddl, qs[0], qs[1]) {
            assert_eq!(schema(&v, "s.t")["key"], json!([]), "{keyed}");
        }
    }
    // A statement that may lose facts leaves each table of the name unread.
    let ddl = format!("{two}; SET search_path = s, public; DROP TABLE t;");
    refused(&ddl, qs[0], qs[1], UNREAD);
    // A name only one relation has is that relation whatever the path, and without a `SET` two
    // schemas are read as they were: the bare name is the table declared bare.
    for ddl in [
        "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE s.u (x integer); SET search_path = s, public;".to_string(),
        format!("{two};"),
        // What a session resets is its own.
        format!("{two}; RESET search_path;"),
    ] {
        assert_eq!(keys_and_nullable(&ddl).0, json!([[0]]), "{ddl}");
    }
    for v in lowered("CREATE TABLE s.t (id integer PRIMARY KEY, a integer); SET search_path = s;", q[0], q[1]) {
        assert_eq!(schema(&v, "s.t")["key"], json!([[0]]));
    }
}

#[test]
fn a_key_added_to_a_partitioned_table_alone_is_not_read() {
    let table = "CREATE TABLE t (id integer NOT NULL, a integer) PARTITION BY RANGE (id)";
    assert_eq!(keys_and_nullable(&format!("{table}; ALTER TABLE ONLY t ADD PRIMARY KEY (id);")).0, json!([]));
    assert_eq!(keys_and_nullable(&format!("{table}; ALTER TABLE t ADD PRIMARY KEY (id);")).0, json!([[0]]));
}

#[test]
fn a_key_is_every_part_or_nothing() {
    // Postgres refuses a constraint over a column the table does not have; the reader, finding one,
    // reads no key and no NOT NULL rather than a key over the columns it found.
    let ddl = "CREATE TABLE t (id integer, a integer, PRIMARY KEY (id, nosuch));";
    assert_eq!(keys_and_nullable(ddl), (json!([]), json!([true, true])));
    let ddl = "CREATE TABLE t (id integer NOT NULL, a integer NOT NULL); ALTER TABLE t ADD UNIQUE (id, nosuch);";
    assert_eq!(keys_and_nullable(ddl).0, json!([]));
}

#[test]
fn a_unique_index_over_plain_columns_is_a_key() {
    let table = "CREATE TABLE t (id integer NOT NULL, a integer NOT NULL)";
    for (index, key) in [
        ("CREATE UNIQUE INDEX i ON t (id)", json!([[0]])),
        ("CREATE UNIQUE INDEX i ON t USING btree (id DESC NULLS LAST, a)", json!([[0, 1]])),
        ("CREATE UNIQUE INDEX i ON t (id) INCLUDE (a)", json!([[0]])),
        // An index is found as a query's reference finds its table.
        ("CREATE UNIQUE INDEX i ON public.t (id)", json!([[0]])),
        ("CREATE UNIQUE INDEX i ON shop.t (id)", json!([[0]])),
        ("CREATE UNIQUE INDEX i ON t (id) NULLS NOT DISTINCT", json!([[0]])),
        ("CREATE UNIQUE INDEX CONCURRENTLY i ON t (id)", json!([[0]])),
        // Partial, under an operator class or a collation, over an expression, or maybe not created.
        ("CREATE UNIQUE INDEX i ON t (id) WHERE a > 0", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id int4_ops)", json!([])),
        ("CREATE UNIQUE INDEX i ON t ((id + 0))", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id, (a + 0))", json!([])),
        ("CREATE UNIQUE INDEX IF NOT EXISTS i ON t (id)", json!([])),
        ("CREATE INDEX i ON t (id)", json!([])),
    ] {
        assert_eq!(keys_and_nullable(&format!("{table}; {index};")).0, key, "{index}");
    }
    let ddl = "CREATE TABLE t (id text NOT NULL, a integer); CREATE UNIQUE INDEX i ON t (id COLLATE \"C\");";
    assert_eq!(keys_and_nullable(ddl).0, json!([]));
}

#[test]
fn a_unique_index_is_no_functional_dependence_and_a_primary_key_using_it_is() {
    // Postgres reads a dependence off a primary key alone, so it rejects the first query.
    let q = "SELECT id, a FROM t GROUP BY id";
    let table = "CREATE TABLE t (id integer NOT NULL, a integer); CREATE UNIQUE INDEX i ON t (id)";
    refused(&format!("{table};"), q, q, "not functionally dependent on GROUP BY");
    lowered(&format!("{table}; ALTER TABLE t ADD CONSTRAINT t_pk PRIMARY KEY USING INDEX i;"), q, q);
}

#[test]
fn a_dropped_or_renamed_unique_index_is_followed() {
    let table = "CREATE TABLE t (id integer NOT NULL, a integer NOT NULL)";
    for (rest, key) in [
        ("CREATE UNIQUE INDEX i ON t (id); DROP INDEX i", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id); DROP INDEX IF EXISTS public.i CASCADE", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id); ALTER INDEX i RENAME TO j; DROP INDEX j", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id); ALTER INDEX i RENAME TO j; DROP INDEX i", json!([[0]])),
        // An unnamed index's name is Postgres's to generate, so any DROP INDEX may be of it.
        ("CREATE UNIQUE INDEX ON t (id); DROP INDEX some_other_index", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id); DROP INDEX some_other_index", json!([[0]])),
        // #348. `ALTER TABLE` takes an index's name too, and renames the index.
        ("CREATE UNIQUE INDEX i ON t (id); ALTER TABLE i RENAME TO j; DROP INDEX j", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id); ALTER TABLE IF EXISTS i RENAME TO j; DROP INDEX j", json!([])),
        ("CREATE UNIQUE INDEX i ON t (id); ALTER TABLE i RENAME TO j; DROP INDEX i", json!([[0]])),
        // Renamed twice, by either statement.
        ("CREATE UNIQUE INDEX i ON t (id); ALTER TABLE i RENAME TO j; ALTER INDEX j RENAME TO k; DROP INDEX k", json!([])),
        // A constraint's index is renamed with the constraint: the other key stays.
        (
            "ALTER TABLE t ADD CONSTRAINT c UNIQUE (id); CREATE UNIQUE INDEX i ON t (a); \
             ALTER TABLE c RENAME TO d; ALTER TABLE t DROP CONSTRAINT d",
            json!([[1]]),
        ),
        // A table of the index's name in another schema is found by the bare name, though Postgres,
        // which searches `public` first, renames the index: its key is followed under neither name.
        ("CREATE TABLE s.i (x integer); CREATE UNIQUE INDEX i ON t (id); ALTER TABLE i RENAME TO j; DROP INDEX j", json!([])),
        // A rename of a table that is one leaves the keys alone.
        ("CREATE TABLE o (x integer); CREATE UNIQUE INDEX i ON t (id); ALTER TABLE o RENAME TO j; DROP INDEX j", json!([[0]])),
    ] {
        assert_eq!(keys_and_nullable(&format!("{table}; {rest};")).0, key, "{rest}");
    }
}

#[test]
fn key_names_are_compared_as_postgres_compares_identifiers() {
    // `"Ix"` and `ix` are two indexes. Read as one, renaming `"Ix"` renamed both, and dropping `ix`
    // then dropped neither: the key on `b` outlived its index.
    let table = "CREATE TABLE t (id integer NOT NULL, a integer NOT NULL, b integer NOT NULL)";
    let cases = [
        (r#"CREATE UNIQUE INDEX "Ix" ON t (a); CREATE UNIQUE INDEX "ix" ON t (b); ALTER INDEX "Ix" RENAME TO j; DROP INDEX "ix""#, json!([[1]])),
        ("CREATE UNIQUE INDEX MyIdx ON t (a); DROP INDEX myidx", json!([])),
        (r#"ALTER TABLE t ADD CONSTRAINT "Con" UNIQUE (a); ALTER TABLE t ADD CONSTRAINT con UNIQUE (b); ALTER TABLE t DROP CONSTRAINT "Con""#, json!([[2]])),
    ];
    for (rest, key) in cases {
        assert_eq!(keys_and_nullable(&format!("{table}; {rest};")).0, key, "{rest}");
    }
    // `USING INDEX "Ix"` takes that index, not `ix`, and makes its column the NOT NULL one.
    let ddl = r#"CREATE TABLE t (id integer NOT NULL, a integer, b integer); CREATE UNIQUE INDEX "ix" ON t (b);
                 CREATE UNIQUE INDEX "Ix" ON t (a); ALTER TABLE t ADD CONSTRAINT t_pk PRIMARY KEY USING INDEX "Ix";"#;
    let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    assert_eq!(schema(&v, "t")["nullable"], json!([false, false, true]));
    assert_eq!(schema(&w, "t")["nullable"], json!([false, false, true]));
    // Two schemas' indexes may share a name, which the keys are matched on bare: a rename then
    // drops both keys, rather than leave the other under the new name for its own DROP to miss.
    let ddl = "CREATE TABLE s1.t (id integer NOT NULL, a integer NOT NULL); CREATE TABLE s2.u (id integer NOT NULL, a integer NOT NULL); \
               CREATE UNIQUE INDEX i ON s1.t (a); CREATE UNIQUE INDEX i ON s2.u (a); ALTER INDEX s1.i RENAME TO j; DROP INDEX s2.i;";
    for v in lowered(ddl, "SELECT a FROM s2.u", "SELECT a FROM s2.u WHERE id > 1") {
        assert_eq!(schema(&v, "s2.u")["key"], json!([]));
    }
}

#[test]
fn a_constraint_using_an_index_takes_its_key() {
    let ddl = "CREATE TABLE t (id integer, a integer); CREATE UNIQUE INDEX i ON t (id); \
               ALTER TABLE t ADD CONSTRAINT t_pk PRIMARY KEY USING INDEX i;";
    assert_eq!(keys_and_nullable(ddl), (json!([[0]]), json!([false, true])), "a primary key is NOT NULL");
    assert_eq!(keys_and_nullable(&format!("{ddl} ALTER TABLE t DROP CONSTRAINT t_pk;")).0, json!([]));
    let ddl = "CREATE TABLE t (id integer NOT NULL, a integer); CREATE UNIQUE INDEX i ON t (id); \
               ALTER TABLE t ADD CONSTRAINT u UNIQUE USING INDEX i DEFERRABLE;";
    assert_eq!(keys_and_nullable(ddl).0, json!([]), "a deferrable constraint is no key");
}

#[test]
fn serial_and_identity_columns_are_not_null() {
    let nullable = |ddl: &str| {
        let [a, b] = lowered(ddl, "SELECT b FROM t", "SELECT b FROM t WHERE b > 1");
        assert_eq!(schema(&a, "t")["nullable"], schema(&b, "t")["nullable"], "{ddl}");
        schema(&a, "t")["nullable"].clone()
    };
    for col in [
        "id serial",
        "id BIGSERIAL",
        "id smallserial",
        "id serial8",
        r#"id "serial""#,
        "id integer GENERATED ALWAYS AS IDENTITY",
        "id bigint GENERATED BY DEFAULT AS IDENTITY (START WITH 10)",
    ] {
        assert_eq!(nullable(&format!("CREATE TABLE t ({col}, b integer);")), json!([false, true]), "{col}");
    }
    for col in [
        "id integer DEFAULT nextval('s')",
        "id integer GENERATED ALWAYS AS (b + 1) STORED",
        // Quoted, the upper-case name is not the keyword: some other type.
        r#"id "SERIAL""#,
    ] {
        assert_eq!(nullable(&format!("CREATE TABLE t ({col}, b integer);")), json!([true, true]), "{col}");
    }
}

const TRIGGER: &str = "which a trigger or rule names";

#[test]
fn dml_on_a_table_a_trigger_names_is_refused() {
    let tables = "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE u (id integer PRIMARY KEY, a integer)";
    let f = "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql AS $$ begin return NEW; end $$";
    let trigger = |on: &str| {
        format!("{tables}; {f}; CREATE TRIGGER tr BEFORE INSERT OR UPDATE OR DELETE ON {on} FOR EACH ROW EXECUTE FUNCTION f();")
    };
    let dml = |t: &str| {
        [
            (format!("INSERT INTO {t} (id, a) VALUES (1, 1), (2, 2)"), format!("INSERT INTO {t} (id, a) VALUES (2, 2), (1, 1)")),
            (format!("UPDATE {t} SET a = 1 WHERE id = 1"), format!("UPDATE {t} SET a = 1 WHERE 1 = id")),
            (format!("DELETE FROM {t} WHERE a > 1"), format!("DELETE FROM {t} WHERE 1 < a")),
        ]
    };
    let ddl = trigger("t");
    for (q0, q1) in dml("t") {
        refused(&ddl, &q0, &q1, TRIGGER);
    }
    // Another table's DML is reduced, and a query only reads the table.
    for (q0, q1) in dml("u") {
        lowered(&ddl, &q0, &q1);
    }
    lowered(&ddl, "SELECT a FROM t WHERE a > 1", "SELECT a FROM t WHERE 1 < a");
    // The trigger's table is found as a reference finds it; and dropping the table drops its
    // triggers, where `DROP TRIGGER` is not followed.
    let [(q0, q1), ..] = dml("t");
    refused(&trigger("public.t"), &q0, &q1, TRIGGER);
    lowered(&format!("{} DROP TABLE t; CREATE TABLE t (id integer PRIMARY KEY, a integer);", trigger("t")), &q0, &q1);
    refused(&format!("{} DROP TRIGGER tr ON t;", trigger("t")), &q0, &q1, TRIGGER);
    // A bare name two schemas declare marks both.
    let ddl = format!(
        "CREATE TABLE a.t (id integer PRIMARY KEY, a integer); CREATE TABLE b.t (id integer PRIMARY KEY, a integer); \
         {f}; CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW EXECUTE FUNCTION f();"
    );
    for s in ["a.t", "b.t"] {
        let [(q0, q1), ..] = dml(s);
        refused(&ddl, &q0, &q1, TRIGGER);
    }
}

// Raw DDL alone: a statement its parser rejects.

fn raw(ddl: &str, q0: &str, q1: &str) -> Result<Value> {
    lower_with_ddl(&format!("{q0};\n{q1};"), ddl, CatalogSource::Declared)
}

#[test]
fn pg_dumps_identity_column_reaches_the_insert_reduction() {
    // sqlparser rejects the sequence options; the column is an identity column all the same.
    let ddl = "CREATE TABLE public.t (id integer NOT NULL, a integer); \
               ALTER TABLE ONLY public.t ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (\n\
                 SEQUENCE NAME public.t_id_seq START WITH 1 INCREMENT BY 1 NO MINVALUE NO MAXVALUE CACHE 1);";
    let [q0, q1] = INSERT;
    expect_refusal(raw(ddl, q0, q1), VOLATILE, ddl);
}

#[test]
fn a_rejected_statement_is_read_as_a_loss_of_what_it_names() {
    let table = "CREATE TABLE t (id integer PRIMARY KEY, a integer)";
    let q = ["SELECT id FROM t", "SELECT id FROM t WHERE a > 1"];
    // One that may change the columns leaves the table unread.
    let ddl = format!("{table}; ALTER TABLE t SET SCHEMA s;");
    expect_refusal(raw(&ddl, q[0], q[1]), UNREAD, &ddl);
    // One that changes nothing read changes nothing.
    let ddl = format!("{table}; ALTER TABLE t CLUSTER ON t_pkey;");
    assert_eq!(schema(&raw(&ddl, q[0], q[1]).unwrap(), "t")["key"], json!([[0]]));
    // A rejected `INHERIT` makes the parent keep no key.
    let ddl = format!("{table}; CREATE TABLE c (id integer, a integer); ALTER TABLE c INHERIT t;");
    assert_eq!(schema(&raw(&ddl, q[0], q[1]).unwrap(), "t")["key"], json!([]));
    // So does one among several operations, of a statement the parser rejects for another of them.
    for alter in ["ALTER TABLE c INHERIT t, CLUSTER ON c_idx", "ALTER TABLE c CLUSTER ON c_idx, INHERIT t"] {
        let ddl = format!("{table}; CREATE TABLE c (id integer, a integer); {alter};");
        assert_eq!(schema(&raw(&ddl, q[0], q[1]).unwrap(), "t")["key"], json!([]), "{alter}");
    }
    // A rejected `CREATE TABLE` takes its name from another schema's table.
    let ddl = "CREATE TABLE s.t (id integer PRIMARY KEY, a integer); CREATE TABLE o (id integer); \
               CREATE TABLE t (LIKE o INCLUDING ALL, a integer);";
    expect_refusal(raw(ddl, q[0], q[1]), UNREAD, ddl);
    // A rejected `CREATE TEMP TABLE` is a temporary relation, which the table made after it under
    // the same name does not replace: the session reads the temporary one.
    let ddl = format!("CREATE TABLE o (id integer); CREATE TEMP TABLE t (LIKE o INCLUDING ALL, a integer); {table};");
    expect_refusal(raw(&ddl, q[0], q[1]), UNREAD, &ddl);
    // #352. `SELECT … INTO t` makes a table `t` whose columns are not read, as `CREATE TABLE t AS`
    // does. Not read at all, it left the bare name to another schema's table and its key.
    let ddl = "CREATE TABLE s.t (id integer PRIMARY KEY, a integer); SELECT 1 AS id, 2 AS a INTO t;";
    expect_refusal(raw(ddl, q[0], q[1]), UNREAD, ddl);
    // A temporary one stands beside the table of its name.
    let ddl = format!("{table}; SELECT 1 AS id, 2 AS a INTO TEMP t;");
    expect_refusal(raw(&ddl, q[0], q[1]), UNREAD, &ddl);
    // A query that makes nothing, and a statement that writes rows, change nothing.
    let ddl = format!("{table}; SELECT 1; WITH x AS (SELECT 1 AS id) INSERT INTO t SELECT id, 2 FROM x;");
    assert_eq!(schema(&raw(&ddl, q[0], q[1]).unwrap(), "t")["key"], json!([[0]]));
    // A rejected `ALTER DOMAIN` may have given the domain a sequence default.
    let ddl = "CREATE DOMAIN d AS integer; CREATE TABLE t (id d, a integer); ALTER DOMAIN d SET DEFAULT nextval('s');";
    let [q0, q1] = INSERT;
    expect_refusal(raw(ddl, q0, q1), VOLATILE, ddl);
}

#[test]
fn a_search_path_set_by_a_statement_the_parser_rejects_is_read_off_its_words() {
    let two = "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE s.t (id integer, a integer)";
    let q = ["SELECT id FROM t", "SELECT id FROM t WHERE a > 1"];
    for set in [
        "SET SCHEMA 's'",
        "ALTER ROLE r SET search_path = s, public",
        "ALTER DATABASE d SET search_path = s, public",
        "SELECT pg_catalog.set_config('search_path', 's, public', false)",
    ] {
        let ddl = format!("{two}; {set};");
        expect_refusal(raw(&ddl, q[0], q[1]), UNREAD, &ddl);
    }
    // Not the session's path: a function's own, and pg_dump's empty one, under which no bare name
    // is found at all.
    for other in [
        "ALTER FUNCTION f() SET search_path = s",
        "SELECT pg_catalog.set_config('search_path', '', false)",
        "SET statement_timeout = 0",
    ] {
        let ddl = format!("{two}; {other};");
        assert_eq!(schema(&raw(&ddl, q[0], q[1]).unwrap(), "t")["key"], json!([[0]]), "{other}");
    }
}

#[test]
fn a_rejected_index_statement_only_loses_keys() {
    let table = "CREATE TABLE t (id integer NOT NULL, a integer); CREATE UNIQUE INDEX i ON t (id)";
    let q = ["SELECT id FROM t", "SELECT id FROM t WHERE a > 1"];
    let key = |ddl: &str| schema(&raw(ddl, q[0], q[1]).unwrap(), "t")["key"].clone();
    assert_eq!(key(&format!("{table};")), json!([[0]]));
    assert_eq!(key(&format!("{table}; DROP INDEX CONCURRENTLY i;")), json!([]));
    assert_eq!(key(&format!("{table}; ALTER INDEX i SET (fillfactor = 70) AND MORE;")), json!([]));
    // A rejected `ALTER TABLE` of a name no relation has may be about the index of that name.
    assert_eq!(key(&format!("{table}; ALTER TABLE i RENAME TO j WITH SOMETHING NEW;")), json!([]));
    assert_eq!(key(&format!("{table}; ALTER TABLE other RENAME TO j WITH SOMETHING NEW;")), json!([[0]]));
    // An index on a partitioned table alone (`ON ONLY`) is rejected, and gives no key.
    assert_eq!(key("CREATE TABLE t (id integer NOT NULL, a integer); CREATE UNIQUE INDEX i ON ONLY t (id);"), json!([]));
}

#[test]
fn a_rule_in_raw_ddl_is_read_off_its_head() {
    // sqlparser does not parse `CREATE RULE`, so raw DDL rejects it and reads its head.
    let table = "CREATE TABLE t (id integer PRIMARY KEY, a integer)";
    let ddl = format!("{table}; CREATE RULE r AS ON DELETE TO t DO INSTEAD NOTHING;");
    expect_refusal(raw(&ddl, "DELETE FROM t WHERE a > 1", "DELETE FROM t WHERE 1 < a"), TRIGGER, &ddl);
    raw(&ddl, "SELECT a FROM t WHERE a > 1", "SELECT a FROM t WHERE 1 < a").unwrap();
    // A rule `ON SELECT` makes the table a view.
    let ddl = format!(r#"{table}; CREATE RULE "_RETURN" AS ON SELECT TO t DO INSTEAD SELECT 1 AS id, 2 AS a;"#);
    expect_refusal(raw(&ddl, "SELECT a FROM t WHERE a > 1", "SELECT a FROM t WHERE 1 < a"), UNREAD, &ddl);
}

/// The `violations` and `references` `ddl` gives table `name`, read both ways off a pair over
/// `t(id, a)`, `Null` where the schema has none.
fn constraints(ddl: &str, name: &str) -> (Value, Value) {
    let [a, b] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    let read = |v: &Value| (schema(v, name)["violations"].clone(), schema(v, name)["references"].clone());
    assert_eq!(read(&a), read(&b), "the two inputs disagree\n{ddl}");
    read(&a)
}

/// The condition of `SELECT id FROM t WHERE <cond>` as the frontend lowers it, over `ddl`.
fn condition(ddl: &str, cond: &str) -> Value {
    let [v, _] = lowered(ddl, &format!("SELECT id FROM t WHERE {cond}"), "SELECT 1 FROM t");
    v["queries"][0]["project"]["source"]["filter"]["condition"].clone()
}

#[test]
fn a_check_reaches_the_plan_as_the_rows_it_rejects() {
    // Postgres refuses a row the CHECK is false on: the rows `WHERE NOT (c)` keeps, not those on
    // which `c` is not true (a NULL `a` passes `CHECK (a > 0)`).
    let plain = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER);";
    let rejected = json!([condition(plain, "NOT (a > 0)")]);
    for ddl in [
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > 0));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, CHECK (a > 0));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT positive CHECK (a > 0));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER); ALTER TABLE t ADD CONSTRAINT positive CHECK (a > 0);",
        // a rename keeps it, and so does a drop of some other name
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT p CHECK (a > 0), CONSTRAINT q CHECK (id > 0));
         ALTER TABLE t RENAME CONSTRAINT p TO r; ALTER TABLE t DROP CONSTRAINT q;",
        // an immutable function, and a cast to a number
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (abs(a) > 0 AND a::numeric > 0));",
        // a date in the ISO form, which every DateStyle reads alike, as text or typed
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d > '2020-01-01'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d > DATE '2020-01-01'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, ts TIMESTAMP CHECK (ts >= '2020-01-01 10:30:00'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, ts TIMESTAMP WITHOUT TIME ZONE CHECK (ts >= '2020-01-01'));",
    ] {
        let (violations, references) = constraints(ddl, "t");
        assert_eq!(violations.as_array().map(Vec::len), Some(1), "{ddl}");
        assert_eq!(references, Value::Null, "{ddl}");
        if ddl.contains("CHECK (a > 0)") {
            assert_eq!(violations, rejected, "{ddl}");
        }
    }
}

#[test]
fn a_check_postgres_may_not_hold_at_the_query_is_left_out() {
    for ddl in [
        // added NOT VALID: the rows before it may break it
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER); ALTER TABLE t ADD CONSTRAINT p CHECK (a > 0) NOT VALID;",
        // dropped, by its name or by a name the reader does not know, which may be the one Postgres
        // generated for an unnamed one
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT p CHECK (a > 0)); ALTER TABLE t DROP CONSTRAINT p;",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > 0)); ALTER TABLE t DROP CONSTRAINT t_a_check;",
        // checked when the row is written: the clock then, a random draw, a date cast to text
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d >= CURRENT_DATE));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > random()));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d::text <> ''));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d || '' <> ''));",
        // the session's TimeZone then: a timestamptz compared with a literal or a timestamp
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, z TIMESTAMPTZ CHECK (z > '2020-01-01 00:00'));",
        // a function of the same name in a schema of the user's
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (public.abs(a) > 0));",
        // a table another inherits from reads its children's rows, which a NO INHERIT one does not hold
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > 0) NO INHERIT); CREATE TABLE c () INHERITS (t);",
        // a literal Postgres read when the constraint was made: the day, the clock, the DateStyle,
        // the TimeZone of then
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d > 'today'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d < 'tomorrow'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, ts TIMESTAMP CHECK (ts < 'now'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, h TIME CHECK (h < 'now'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d > '01/02/2020'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, d DATE CHECK (d >= DATE 'today'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, ts TIMESTAMP CHECK (ts >= TIMESTAMPTZ '2020-01-01 00:00:00'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, h TIMETZ CHECK (h <> '10:00'));",
        // a timetz against a time, which Postgres stores through the STABLE cast to timetz, and a
        // money cast to a number, STABLE as it reads lc_monetary
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, tz TIMETZ NOT NULL CHECK (tz > TIME '10:00'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, tz TIME WITH TIME ZONE CHECK (tz > TIME '10:00'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, m MONEY CHECK (CAST(m AS NUMERIC) > 0));",
        // a cast to a type whose name only begins as a number's does
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, s VARCHAR CHECK (s::interval > '1 day'));",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, s VARCHAR CHECK (s::int4range <> 'empty'));",
        // a unique index of the CHECK's name is no constraint, so DROP CONSTRAINT drops the CHECK
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, CONSTRAINT pos CHECK (a > 0));
         CREATE UNIQUE INDEX pos ON t (a); ALTER TABLE t DROP CONSTRAINT pos;",
    ] {
        assert_eq!(constraints(ddl, "t").0, Value::Null, "{ddl}");
    }
    // ... and keeps the index
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, CONSTRAINT pos CHECK (a > 0));
               CREATE UNIQUE INDEX pos ON t (a); ALTER TABLE t DROP CONSTRAINT pos;";
    assert_eq!(keys_and_nullable(ddl).0, json!([[0], [1]]), "{ddl}");
}

#[test]
fn a_check_is_carried_only_where_the_plan_has_the_declared_columns_and_scans_the_table() {
    // Under an inferred catalog, `t` holds only the column the queries read, `id`: the CHECK's
    // column 0 would be it.
    let src = "CREATE TABLE t (id INTEGER, a INTEGER CHECK (a > 0));
               SELECT id FROM t WHERE id <= 0;
               SELECT id FROM t WHERE false;";
    let inferred = lower_with(src, CatalogSource::Inferred).unwrap();
    assert_eq!(schema(&inferred, "t")["types"], json!(["INTEGER"]));
    assert_eq!(schema(&inferred, "t")["violations"], Value::Null);
    // Seeded, the schema is the declared one, and the CHECK is carried.
    let seeded = lower_with(src, CatalogSource::InferredSeeded).unwrap();
    assert_eq!(schema(&seeded, "t")["violations"].as_array().map(Vec::len), Some(1));
    // A table the queries do not scan gets none: sqleq-cvc5 would not assert it.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > 0));
               CREATE TABLE u (id INTEGER PRIMARY KEY, b INTEGER CHECK (b > 0));";
    let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    for v in [v, w] {
        assert_eq!(schema(&v, "t")["violations"].as_array().map(Vec::len), Some(1));
        assert_eq!(schema(&v, "u")["violations"], Value::Null);
    }
}

#[test]
fn a_foreign_key_reaches_the_plan_as_columns_of_the_parent() {
    // `p` is the schema at index 0: `t(id, a)`'s column 1 references `p`'s column 0
    let reference = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    for ddl in [
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));",
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p);",
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, FOREIGN KEY (a) REFERENCES p (k));",
        "CREATE TABLE p (k INTEGER UNIQUE NOT NULL); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER);
         ALTER TABLE t ADD CONSTRAINT r FOREIGN KEY (a) REFERENCES p (k);",
        // the parent renamed: the reference follows it, whatever takes the old name
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p RENAME TO q; CREATE TABLE p (k INTEGER PRIMARY KEY);",
        // a key added to the parent afterwards changes nothing
        "CREATE TABLE p (k INTEGER PRIMARY KEY, j INTEGER); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p ADD CONSTRAINT j_key UNIQUE (j);",
        // nor does a key on the columns made after the reference, dropped
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT u UNIQUE (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p ADD CONSTRAINT v UNIQUE (k); ALTER TABLE p DROP CONSTRAINT v;",
        // with no column list, the primary key, though an older unique index is on its columns
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX pix ON p (k); ALTER TABLE p ADD CONSTRAINT pk PRIMARY KEY (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p);",
    ] {
        let [v, _] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
        let refs = &schema(&v, "t")["references"];
        let parent = v["schemas"][refs[0]["table"].as_u64().unwrap() as usize]["name"].clone();
        assert_eq!(parent, if ddl.contains("RENAME TO q") { json!("q") } else { json!("p") }, "{ddl}");
        if !ddl.contains("RENAME TO q") {
            assert_eq!(constraints(ddl, "t").1, reference, "{ddl}");
        }
    }
}

#[test]
fn a_constraint_is_carried_only_under_a_ddl_the_reader_follows_whole() {
    // The PR #306/#307 reviews' histories: each statement below can undo a reference or a CHECK
    // in Postgres, and none is one the reader models, so with any of them in the DDL no table
    // keeps either. `catalog::modelled` lists the statements it follows.
    let fk = "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k) ON DELETE CASCADE);";
    let check = "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > 0));";
    for extra in [
        // a rule that cancels the cascade without an error, conditional or doing another command
        "CREATE RULE keep AS ON DELETE TO t WHERE old.id > 0 DO INSTEAD NOTHING;",
        // a trigger, renamed or not, and triggers off on either side
        "CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TRIGGER a BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION keep(); ALTER TRIGGER a ON t RENAME TO b;",
        "ALTER TABLE t DISABLE TRIGGER USER;",
        "ALTER TABLE p DISABLE TRIGGER ALL; ALTER TABLE p ENABLE TRIGGER ALL;",
        // a setting, in any spelling, and row security
        "SET session_replication_role = \"replica\";",
        "SET session_replication_role = E'replica';",
        "SET standard_conforming_strings = off;",
        "ALTER TABLE t ENABLE ROW LEVEL SECURITY;",
        // a partition, inheritance, a domain, a function, a view, a dropped index
        "CREATE TABLE q (id INTEGER NOT NULL, a INTEGER) PARTITION BY LIST (id);",
        "CREATE TABLE c () INHERITS (p);",
        "CREATE DOMAIN dom AS INTEGER;",
        "CREATE FUNCTION abs(integer) RETURNS integer LANGUAGE sql AS 'SELECT 1';",
        "CREATE VIEW w AS SELECT 1 AS x;",
        "CREATE UNIQUE INDEX pix ON p (k); DROP INDEX pix;",
        // a column added, a temporary table, a transaction
        "ALTER TABLE p ADD COLUMN z INTEGER;",
        "CREATE TEMPORARY TABLE x (y INTEGER);",
        "CREATE TABLE pg_temp.x (y INTEGER);",
        "BEGIN; COMMIT;",
    ] {
        let ddl = format!("{fk} {extra}");
        assert_eq!(constraints(&ddl, "t").1, Value::Null, "{ddl}");
        let ddl = format!("{check} {extra}");
        assert_eq!(constraints(&ddl, "t").0, Value::Null, "{ddl}");
    }
    // Without them both are carried.
    assert_ne!(constraints(fk, "t").1, Value::Null);
    assert_ne!(constraints(check, "t").0, Value::Null);
}

#[test]
fn a_reference_goes_with_any_key_on_its_columns() {
    // Postgres ties a reference to the first index made on its columns, by an order of its own
    // within one statement: in one `ALTER TABLE … ADD …, ADD …` as written, in a `CREATE TABLE` a
    // table constraint written before a column before that column's own. The reader does not work
    // that out: the reference goes with any key on its columns that was there when it was made.
    for ddl in [
        "CREATE TABLE p (k INTEGER NOT NULL); ALTER TABLE p ADD CONSTRAINT u UNIQUE (k), ADD CONSTRAINT pk PRIMARY KEY (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT u CASCADE;",
        "CREATE TABLE p (CONSTRAINT t1 UNIQUE NULLS NOT DISTINCT (k), k INTEGER NOT NULL CONSTRAINT c1 UNIQUE);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT t1 CASCADE;",
        "CREATE TABLE p (k INTEGER NOT NULL); ALTER TABLE p ADD CONSTRAINT u UNIQUE (k), ADD CONSTRAINT pk PRIMARY KEY (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT pk CASCADE;",
        // one index in Postgres, the primary key named `u` (#345): dropping `u` drops the key
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT u UNIQUE (k), PRIMARY KEY (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT u CASCADE;",
        // the same in Postgres's order, where the reader may lose a reference Postgres kept
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT u UNIQUE (k)); ALTER TABLE p ADD CONSTRAINT v UNIQUE (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT v;",
    ] {
        assert_eq!(constraints(ddl, "t").1, Value::Null, "{ddl}");
    }
}

#[test]
fn a_foreign_key_postgres_may_not_hold_is_left_out() {
    for ddl in [
        // checked at commit, so a query inside the transaction can read a row that breaks it
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k) DEFERRABLE INITIALLY DEFERRED);",
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER);
         ALTER TABLE t ADD CONSTRAINT r FOREIGN KEY (a) REFERENCES p (k) NOT VALID;",
        // dropped, by name or by a name the reader does not know
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT r REFERENCES p (k)); ALTER TABLE t DROP CONSTRAINT r;",
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE t DROP CONSTRAINT t_a_fkey;",
        // the parent's key dropped, which takes the reference with it, or the parent dropped
        "CREATE TABLE p (k INTEGER, CONSTRAINT pk PRIMARY KEY (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT pk CASCADE;",
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); DROP TABLE p CASCADE;",
        // a parent whose columns the reader no longer knows
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p ADD COLUMN z INTEGER;",
        // a text reference under a column collation, whose `=` need not be identity
        "CREATE TABLE p (k TEXT COLLATE \"C\" PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT COLLATE \"C\" REFERENCES p (k));",
        // a table another inherits from: its children's rows hold no reference
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); CREATE TABLE c () INHERITS (t);",
        // the parent's key dropped and made again: Postgres dropped the reference with the key
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT pk PRIMARY KEY (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p DROP CONSTRAINT pk CASCADE; ALTER TABLE p ADD CONSTRAINT pk PRIMARY KEY (k);",
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         DROP INDEX pix CASCADE; CREATE UNIQUE INDEX pix ON p (k);",
        // of two keys on the columns, the first made is the one Postgres ties it to, and it goes
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT u UNIQUE (k)); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p DROP CONSTRAINT u CASCADE;",
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX pix ON p (k); ALTER TABLE p ADD CONSTRAINT u UNIQUE (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         DROP INDEX pix CASCADE;",
        // in one CREATE TABLE the primary key's index is made first, whatever the order written (and
        // Postgres makes no index for a UNIQUE on the same columns), so the reference is tied to it
        "CREATE TABLE p (k INTEGER CONSTRAINT uq UNIQUE, CONSTRAINT pk PRIMARY KEY (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT pk CASCADE;",
        // the first made under an operator class or a collation, which the provers take no key
        // from, is the one Postgres ties it to
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX px ON p (k int4_ops); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         DROP INDEX px CASCADE;",
        "CREATE TABLE p (k TEXT NOT NULL); CREATE UNIQUE INDEX pc ON p (k COLLATE \"C\"); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT REFERENCES p (k));
         DROP INDEX pc CASCADE;",
        // made IF NOT EXISTS, it is the one Postgres ties it to if it was made, and the next if it
        // was not (a relation of its name was there): the reference holds only while both are
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX IF NOT EXISTS pi ON p (k); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         DROP INDEX pix;",
        // no column list: the primary key when the reference was made, which went with its key
        "CREATE TABLE p (k INTEGER NOT NULL, j INTEGER NOT NULL, CONSTRAINT pk PRIMARY KEY (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p);
         ALTER TABLE p DROP CONSTRAINT pk CASCADE; ALTER TABLE p ADD CONSTRAINT pk2 PRIMARY KEY (j);",
        // triggers off, even for a while, let rows in that no reference checked
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE t DISABLE TRIGGER ALL;",
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p DISABLE TRIGGER ALL; ALTER TABLE p ENABLE TRIGGER ALL;",
        // a trigger that keeps a row ON DELETE CASCADE would remove
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k) ON DELETE CASCADE);
         CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TRIGGER keep BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION keep();",
        // row security on the parent: a query may see the child row and not its parent
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p ENABLE ROW LEVEL SECURITY;",
        // the foreign keys' own triggers off on a replica, or in a session's replication role
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE t ENABLE REPLICA TRIGGER \"RI_ConstraintTrigger_c_16390\";",
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         SET session_replication_role = replica; SET session_replication_role = origin;",
        // a BEFORE UPDATE trigger on the child can cancel ON DELETE SET NULL and ON UPDATE CASCADE
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k) ON DELETE SET NULL);
         CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TRIGGER keep BEFORE UPDATE ON t FOR EACH ROW EXECUTE FUNCTION keep();",
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k) ON UPDATE CASCADE);
         CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TRIGGER keep BEFORE UPDATE ON t FOR EACH ROW EXECUTE FUNCTION keep();",
        // one there when the reference is made counts, though dropped after
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER);
         CREATE TRIGGER keep BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION keep();
         ALTER TABLE t ADD CONSTRAINT r FOREIGN KEY (a) REFERENCES p (k) ON DELETE CASCADE; DROP TRIGGER keep ON t;",
    ] {
        assert_eq!(constraints(ddl, "t").1, Value::Null, "{ddl}");
    }
    // A TIMESTAMP column and a TIMESTAMPTZ one, both emitted as TIMESTAMP, which Postgres matches
    // under the writer's TimeZone.
    let ddl = "CREATE TABLE p (k TIMESTAMPTZ PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a TIMESTAMP REFERENCES p (k));";
    let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE id > 1");
    assert_eq!(schema(&v, "t")["references"], Value::Null);
    assert_eq!(schema(&w, "t")["references"], Value::Null);
}
