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

/// Two `INSERT`s that leave `id` out, from a source whose rows come in no stated order: refused
/// where `id`'s default is not a function of the row, which numbers them in the order they come.
const INSERT: [&str; 2] = ["INSERT INTO t (a) SELECT a FROM t", "INSERT INTO t (a) SELECT a FROM t WHERE a > 1"];
const VOLATILE: &str = "whose default is not a function of the row";
const UNREAD: &str = "declared, but its columns are not read";
/// What a DDL with a statement that drops, renames or moves something is refused for
/// (`catalog::unsupported_ddl`).
const CHANGES: &str = "a statement that drops, renames or moves what the DDL declared is not read";
/// What a schema file with a query or a DML statement is refused for (#376).
const ROWS: &str = "a query or a DML statement beside the DDL is not read";

/// What a pair file is refused for when it holds a statement the frontend's parser does not read:
/// it is parsed whole, where raw DDL is parsed a statement at a time.
const UNPARSED: &str = "Postgres syntax the frontend's parser does not read";

/// `ddl` is refused whole, from a pair file and as raw DDL, for a statement that drops, renames or
/// moves what it declared: whatever the pair over it reads. A pair file may be refused sooner, for
/// a statement its parser does not read.
fn not_read(ddl: &str) {
    let [file, raw] = both(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    expect_refusal(raw, CHANGES, ddl);
    match file {
        Err(FrontendError::Unsupported(m)) => {
            assert!(m.contains(CHANGES) || m.contains(UNPARSED), "refused for {m:?}\n{ddl}")
        }
        other => panic!("expected the pair file to be refused, got {other:?}\n{ddl}"),
    }
}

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
fn a_later_statement_takes_back_a_fact_and_no_object() {
    // A `NOT NULL` set and dropped again is a fact about a column, and is followed.
    let ddl = "CREATE TABLE t (id integer PRIMARY KEY, a integer NOT NULL); \
               ALTER TABLE t ALTER COLUMN a DROP NOT NULL;";
    assert_eq!(keys_and_nullable(ddl), (json!([[0]]), json!([false, true])));
    // A constraint dropped or renamed is an object taken back, and the DDL is not read.
    not_read(
        "CREATE TABLE t (id integer, a integer NOT NULL, CONSTRAINT t_pk PRIMARY KEY (id)); \
         ALTER TABLE t DROP CONSTRAINT t_pk;",
    );
    not_read(
        "CREATE TABLE t (id integer NOT NULL, a integer); \
         ALTER TABLE t ADD CONSTRAINT k UNIQUE (id); ALTER TABLE t RENAME CONSTRAINT k TO j;",
    );
}

#[test]
fn a_ddl_that_drops_renames_or_moves_what_it_declared_is_not_read() {
    let table = "CREATE TABLE t (id integer PRIMARY KEY, a integer)";
    // Every `DROP`, whatever it names and however it is written.
    for drop in [
        "DROP TABLE t",
        "DROP TABLE IF EXISTS nosuch",
        "DROP TABLE t CASCADE",
        "DROP VIEW v",
        "DROP MATERIALIZED VIEW mv",
        "DROP INDEX i",
        "DROP INDEX CONCURRENTLY i",
        "DROP SCHEMA s CASCADE",
        "DROP SEQUENCE q",
        "DROP TYPE ty CASCADE",
        "DROP DOMAIN d CASCADE",
        "DROP COLLATION c CASCADE",
        "DROP FUNCTION f()",
        "DROP TRIGGER tr ON t",
        "DROP RULE r ON t",
        "DROP EXTENSION e",
        "DROP OWNED BY someone",
    ] {
        not_read(&format!("{table}; {drop};"));
        // Before the table as after it: a schema file that clears the way first.
        not_read(&format!("{drop}; {table};"));
    }
    // An `ALTER TABLE` that drops, renames or moves.
    for op in [
        "DROP CONSTRAINT t_pkey",
        "DROP CONSTRAINT IF EXISTS nosuch",
        "DROP CONSTRAINT t_pkey CASCADE",
        "DROP COLUMN a",
        "DROP a",
        "RENAME TO u",
        "RENAME COLUMN a TO b",
        "RENAME a TO b",
        "RENAME CONSTRAINT t_pkey TO k",
        "SET SCHEMA s",
        "ADD COLUMN b integer, DROP COLUMN a",
    ] {
        not_read(&format!("{table}; ALTER TABLE t {op};"));
    }
    // An `ALTER` of any other object that renames or moves it, or drops a part of it.
    for alter in [
        "CREATE UNIQUE INDEX i ON t (a); ALTER INDEX i RENAME TO j",
        "CREATE VIEW v AS SELECT 1 AS x; ALTER VIEW v RENAME TO w",
        "ALTER MATERIALIZED VIEW mv RENAME TO mw",
        "ALTER SEQUENCE q RENAME TO r",
        "ALTER SEQUENCE q SET SCHEMA s",
        "ALTER SCHEMA s RENAME TO s2",
        "ALTER TYPE ty RENAME TO ty2",
        "ALTER TYPE ty SET SCHEMA s",
        "ALTER TYPE ty DROP ATTRIBUTE x",
        "ALTER DOMAIN d RENAME TO d2",
        "ALTER DOMAIN d DROP CONSTRAINT c",
        "ALTER TRIGGER tr ON t RENAME TO tr2",
    ] {
        not_read(&format!("{table}; {alter};"));
    }
    // What drops a fact and no object, or changes nothing the catalog reads, is still read.
    for kept in [
        "ALTER TABLE t ALTER COLUMN a SET NOT NULL; ALTER TABLE t ALTER COLUMN a DROP NOT NULL",
        "ALTER TABLE t ALTER COLUMN a SET DEFAULT 1; ALTER TABLE t ALTER COLUMN a DROP DEFAULT",
        "ALTER TABLE t OWNER TO someone",
        "ALTER TABLE ONLY public.t ADD CONSTRAINT u UNIQUE (a)",
        "COMMENT ON TABLE t IS 'the rename of a drop'",
    ] {
        assert_eq!(keys_and_nullable(&format!("{table}; {kept};")).1, json!([false, true]), "{kept}");
    }
}

#[test]
fn an_alter_table_if_exists_is_not_read() {
    // #368. Postgres skips the statement where the name finds no table, and the reader finds a
    // table by a name whose qualifier the DDL does not declare. So `p` got a key Postgres never
    // made, and `SELECT DISTINCT id` over it was `SELECT id`.
    const SKIPPED: &str = "a statement that runs only where its table exists is not read";
    let q = ["SELECT id FROM p", "SELECT DISTINCT id FROM p"];
    for ddl in [
        "CREATE TABLE p (id integer NOT NULL); ALTER TABLE IF EXISTS nosuch.p ADD PRIMARY KEY (id);",
        "CREATE TABLE p (id integer NOT NULL); ALTER TABLE IF EXISTS pg_temp.p ADD PRIMARY KEY (id);",
        "CREATE SCHEMA s; CREATE TABLE s.p (id integer NOT NULL); ALTER TABLE IF EXISTS p ADD PRIMARY KEY (id);",
        // Where the table is there, too: the reader does not say which case it is in.
        "CREATE TABLE p (id integer NOT NULL); ALTER TABLE IF EXISTS p ADD PRIMARY KEY (id);",
        "CREATE TABLE p (id integer NOT NULL); ALTER TABLE IF EXISTS ONLY p ALTER COLUMN id DROP NOT NULL;",
    ] {
        refused(ddl, q[0], q[1], SKIPPED);
    }
    // The statement without `IF EXISTS` is one Postgres ran, or the DDL is not what a database ran.
    let ddl = "CREATE TABLE p (id integer NOT NULL); ALTER TABLE p ADD PRIMARY KEY (id);";
    lowered(ddl, q[0], q[1]);
}

#[test]
fn a_statement_that_runs_code_is_not_read() {
    // Code a `DO` block or a called procedure runs may drop a constraint as any statement may.
    const CODE: &str = "a statement that runs code is not read";
    let table = "CREATE TABLE t (id integer PRIMARY KEY, a integer)";
    let q = ["SELECT id FROM t", "SELECT DISTINCT id FROM t"];
    refused(&format!("{table}; CALL m();"), q[0], q[1], CODE);
    // The frontend's parser reads neither a `DO` block nor this procedure, so a pair file with
    // one is refused for that, and raw DDL, parsed a statement at a time, for the code.
    for ddl in [
        format!("{table}; DO $$ BEGIN ALTER TABLE t DROP CONSTRAINT t_pkey; END $$;"),
        format!("{table}; CREATE PROCEDURE m() LANGUAGE sql AS 'ALTER TABLE t DROP CONSTRAINT t_pkey'; CALL m();"),
    ] {
        expect_refusal(raw(&ddl, q[0], q[1]), CODE, &ddl);
        expect_refusal(lower_with(&format!("{ddl}\n{};\n{};", q[0], q[1]), CatalogSource::Declared), UNPARSED, &ddl);
    }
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
    // A drop is refused wherever it stands, in a transaction that was rolled back too: the DDL
    // is refused for the statement before the reader says which statements took effect.
    not_read(&format!("{table}; BEGIN; DROP TABLE t; CREATE TABLE t (id integer PRIMARY KEY, a integer); ROLLBACK;"));
    not_read(
        "CREATE TABLE t (id integer, a integer, CONSTRAINT k PRIMARY KEY (id)); \
         BEGIN; ALTER TABLE t DROP CONSTRAINT k; ROLLBACK;",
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
fn the_key_declarations_of_one_create_table_over_the_same_columns_are_one_key() {
    // #345. Postgres makes one constraint of the declarations of one `CREATE TABLE` that would be
    // the same index, and the catalog has one key for them. Which name the one constraint has
    // only mattered to a later `DROP CONSTRAINT`, and a DDL with one is not read.
    let table = |declared: &str| format!("CREATE TABLE t (id integer NOT NULL, a integer, {declared})");
    for declared in [
        "CONSTRAINT u UNIQUE (id), PRIMARY KEY (id)",
        "PRIMARY KEY (id), CONSTRAINT u UNIQUE (id)",
        "CONSTRAINT pk PRIMARY KEY (id), CONSTRAINT u UNIQUE (id)",
        "CONSTRAINT u1 UNIQUE (id), CONSTRAINT u2 UNIQUE (id)",
        "UNIQUE (id), CONSTRAINT w UNIQUE (id), CONSTRAINT x UNIQUE (id)",
    ] {
        assert_eq!(keys_and_nullable(&format!("{};", table(declared))).0, json!([[0]]), "{declared}");
        not_read(&format!("{}; ALTER TABLE t DROP CONSTRAINT u;", table(declared)));
    }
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
        "ALTER COLUMN a TYPE bigint",
        "ALTER COLUMN nosuch DROP NOT NULL",
        "ADD COLUMN b integer, OWNER TO u",
    ] {
        refused(&format!("{table}; ALTER TABLE t {op};"), "SELECT id FROM t", "SELECT id FROM t WHERE a > 1", UNREAD);
    }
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
    refused(&format!("{ddl}; ALTER TABLE t ALTER COLUMN id DROP NOT NULL;"), q[0], q[1], UNREAD);
    // Unless it only adds facts, which it does to no table.
    for v in lowered(&format!("{ddl}; ALTER TABLE t ALTER COLUMN a SET NOT NULL;"), q[0], q[1]) {
        assert_eq!(schema(&v, "a.t")["nullable"], json!([false, true]));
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
    ] {
        shadowed(ddl);
    }
    // A later statement that drops or renames one of the two is one the DDL is refused for.
    not_read(&format!("{keyed}; CREATE TEMP TABLE t {cols}; DROP TABLE t;"));
    not_read(&format!("{keyed}; CREATE TEMP TABLE u {query}; ALTER TABLE u RENAME TO t;"));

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
    // Not two relations: `IF NOT EXISTS` over the table.
    let ddl = "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE IF NOT EXISTS t (id integer, a integer);";
    assert_eq!(keys_and_nullable(ddl).0, json!([[0]]), "{ddl}");
}

#[test]
fn a_create_table_if_not_exists_whose_outcome_the_reader_cannot_tell_is_not_read() {
    // #369. `public.p` and a bare `p` are one place to Postgres, which makes no second table, and
    // were two names to the reader, which read the second table with its key: `SELECT DISTINCT
    // id` over it was `SELECT id`.
    const UNKNOWN: &str = "and so makes no table, is not read";
    let q = ["SELECT id FROM p", "SELECT DISTINCT id FROM p"];
    for ddl in [
        "CREATE TABLE public.p (id integer NOT NULL); CREATE TABLE IF NOT EXISTS p (id integer PRIMARY KEY);",
        "CREATE TABLE p (id integer NOT NULL); CREATE TABLE IF NOT EXISTS public.p (id integer PRIMARY KEY);",
        // Under any schema: where a bare name goes is the search path's to say.
        "CREATE SCHEMA s; CREATE TABLE s.p (id integer NOT NULL); CREATE TABLE IF NOT EXISTS p (id integer PRIMARY KEY);",
        // A view has the name as a table has.
        "CREATE VIEW public.p AS SELECT 1 AS id; CREATE TABLE IF NOT EXISTS p (id integer PRIMARY KEY);",
    ] {
        refused(ddl, q[0], q[1], UNKNOWN);
    }
    // One name, looked up along two search paths: Postgres makes `s.p`, with no key, and the
    // reader took the statement for skipped.
    let ddl = "CREATE TABLE p (id integer PRIMARY KEY); CREATE SCHEMA s; SET search_path = s, public; \
               CREATE TABLE IF NOT EXISTS p (id integer NOT NULL);";
    refused(ddl, q[0], q[1], "the p declared before the search path was set");

    // What the reader can tell is read as before. The same name twice is one table, and under a
    // search path too when both statements come after it.
    for ddl in [
        "CREATE TABLE t (id integer PRIMARY KEY, a integer); CREATE TABLE IF NOT EXISTS t (id integer, a integer);",
        "CREATE SCHEMA s; CREATE TABLE s.t (id integer PRIMARY KEY, a integer); CREATE TABLE IF NOT EXISTS s.t (id integer, a integer);",
        "CREATE SCHEMA s; SET search_path = s; CREATE TABLE t (id integer PRIMARY KEY, a integer); \
         CREATE TABLE IF NOT EXISTS t (id integer, a integer);",
    ] {
        let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
        assert_eq!(v["schemas"][0]["key"], json!([[0]]), "{ddl}");
        assert_eq!(w["schemas"][0]["key"], json!([[0]]), "{ddl}");
    }
    // Two names each written with its schema are two tables.
    let ddl = "CREATE SCHEMA a; CREATE SCHEMA b; CREATE TABLE a.t (id integer PRIMARY KEY, a integer); \
               CREATE TABLE IF NOT EXISTS b.t (id integer, a integer);";
    for v in lowered(ddl, "SELECT id FROM a.t", "SELECT id FROM b.t") {
        assert_eq!(schema(&v, "a.t")["key"], json!([[0]]));
        assert_eq!(schema(&v, "b.t")["key"], json!([]));
    }
    // A temporary table and a permanent one are two places, whatever their names: Postgres looks
    // for the name where the new table would go.
    let ddl = "CREATE TABLE public.t (id integer PRIMARY KEY, a integer); CREATE TEMP TABLE IF NOT EXISTS t (id integer, a integer);";
    assert_eq!(keys_and_nullable(ddl).0, json!([]));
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
    let ddl = format!("{two}; SET search_path = s, public; ALTER TABLE t ALTER COLUMN id DROP NOT NULL;");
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
fn a_ddl_that_drops_or_renames_an_index_is_not_read() {
    // Each of these was followed, and #371 and #374 are two of the ways following them went
    // wrong: a constraint's rename that renamed another table's index, and a name a cascade had
    // dropped and a later statement reused.
    let table = "CREATE TABLE t (id integer NOT NULL, a integer NOT NULL)";
    for rest in [
        "CREATE UNIQUE INDEX i ON t (id); DROP INDEX i",
        "CREATE UNIQUE INDEX i ON t (id); DROP INDEX IF EXISTS public.i CASCADE",
        "CREATE UNIQUE INDEX i ON t (id); ALTER INDEX i RENAME TO j",
        "CREATE UNIQUE INDEX ON t (id); DROP INDEX some_other_index",
        // #348. `ALTER TABLE` takes an index's name too, and renames the index.
        "CREATE UNIQUE INDEX i ON t (id); ALTER TABLE i RENAME TO j",
        "CREATE UNIQUE INDEX i ON t (id); ALTER TABLE IF EXISTS i RENAME TO j",
        // A constraint's index is renamed with the constraint.
        "ALTER TABLE t ADD CONSTRAINT c UNIQUE (id); CREATE UNIQUE INDEX i ON t (a); ALTER TABLE c RENAME TO d",
        // Names that differ in case are two indexes, and a rename or a drop of either is refused.
        r#"CREATE UNIQUE INDEX "Ix" ON t (a); CREATE UNIQUE INDEX "ix" ON t (id); ALTER INDEX "Ix" RENAME TO j"#,
        "CREATE UNIQUE INDEX MyIdx ON t (a); DROP INDEX myidx",
        r#"ALTER TABLE t ADD CONSTRAINT "Con" UNIQUE (a); ALTER TABLE t DROP CONSTRAINT "Con""#,
    ] {
        not_read(&format!("{table}; {rest};"));
    }
}

#[test]
fn the_histories_the_reader_followed_wrongly_are_not_read() {
    // #371. `RENAME CONSTRAINT` of a CHECK renamed the unique index of its name with it, and the
    // later `DROP CONSTRAINT` took the wrong key: `b` kept one Postgres had dropped.
    refused(
        "CREATE TABLE customers (id INTEGER NOT NULL, b INTEGER NOT NULL, CONSTRAINT u CHECK (id > 0)); \
         CREATE UNIQUE INDEX u ON customers (id); ALTER TABLE customers RENAME CONSTRAINT u TO v; \
         CREATE UNIQUE INDEX v ON customers (b); ALTER TABLE customers ADD CONSTRAINT c UNIQUE USING INDEX v; \
         ALTER TABLE customers DROP CONSTRAINT c;",
        "SELECT DISTINCT b FROM customers",
        "SELECT b FROM customers",
        CHANGES,
    );
    // #374. `DROP TABLE … CASCADE` dropped the reference `fk0` with its parent, and the reader
    // kept the name: reused by a key, and dropped again, it left `customers` a key and `orders`
    // a reference Postgres had dropped.
    refused(
        "CREATE TABLE p0 (id INTEGER PRIMARY KEY); \
         CREATE TABLE customers (id INTEGER NOT NULL, x INTEGER CONSTRAINT fk0 REFERENCES p0 (id)); \
         DROP TABLE p0 CASCADE; CREATE UNIQUE INDEX ON customers (id); \
         CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id)); \
         ALTER TABLE customers ADD CONSTRAINT fk0 UNIQUE USING INDEX customers_id_idx; \
         ALTER TABLE customers DROP CONSTRAINT fk0 CASCADE;",
        "SELECT id FROM orders o WHERE NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = o.cid)",
        "SELECT id FROM orders WHERE false",
        CHANGES,
    );
    // #377. A renamed column, of a table the pair does not read.
    refused(
        "CREATE TABLE customers (id INTEGER PRIMARY KEY); \
         CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id)); \
         CREATE TABLE x (a INTEGER); ALTER TABLE x RENAME COLUMN a TO b;",
        "SELECT id FROM orders",
        "SELECT id FROM orders WHERE cid > 0",
        CHANGES,
    );
    // A schema dropped with its tables, and made again: the table of the second `CREATE` has no
    // key, and the reader skipped it for the one it still held.
    refused(
        "CREATE SCHEMA s; CREATE TABLE s.p (id integer PRIMARY KEY); DROP SCHEMA s CASCADE; \
         CREATE SCHEMA s; CREATE TABLE IF NOT EXISTS s.p (id integer);",
        "SELECT id FROM s.p",
        "SELECT DISTINCT id FROM s.p",
        CHANGES,
    );
    // A view renamed onto a name, so that the `CREATE TABLE IF NOT EXISTS` after it makes nothing.
    refused(
        "CREATE VIEW v AS SELECT 1 AS id; ALTER VIEW v RENAME TO p; CREATE TABLE IF NOT EXISTS p (id integer PRIMARY KEY);",
        "SELECT id FROM p",
        "SELECT DISTINCT id FROM p",
        CHANGES,
    );
}

#[test]
fn a_ddl_that_only_declares_and_adds_is_read_as_before() {
    // What `pg_dump` writes: the tables, and each constraint in an `ALTER TABLE ONLY` after them.
    let ddl = "CREATE TABLE customers (id INTEGER NOT NULL); CREATE TABLE orders (id INTEGER NOT NULL, cid INTEGER NOT NULL); \
               ALTER TABLE ONLY customers ADD CONSTRAINT customers_pkey PRIMARY KEY (id); \
               ALTER TABLE ONLY orders ADD CONSTRAINT orders_pkey PRIMARY KEY (id); \
               ALTER TABLE ONLY orders ADD CONSTRAINT orders_cid_fkey FOREIGN KEY (cid) REFERENCES customers(id);";
    let q = ["SELECT o.id FROM orders o JOIN customers c ON c.id = o.cid", "SELECT id FROM orders"];
    for v in lowered(ddl, q[0], q[1]) {
        assert_eq!(schema(&v, "customers")["key"], json!([[0]]));
        assert_eq!(schema(&v, "orders")["key"], json!([[0]]));
        // #377: an `ALTER TABLE ONLY` is read for its key, and its reference is not carried.
        assert_eq!(schema(&v, "orders")["references"], Value::Null);
    }
    // The same constraints without `ONLY` carry the reference too.
    for v in lowered(&ddl.replace("ALTER TABLE ONLY", "ALTER TABLE"), q[0], q[1]) {
        assert_eq!(schema(&v, "orders")["key"], json!([[0]]));
        assert_eq!(schema(&v, "orders")["references"].as_array().map(Vec::len), Some(1), "{v}");
    }
    // An index on a table named with a schema the DDL does not declare keys the bare table.
    let ddl = "CREATE TABLE t (id integer NOT NULL, a integer); CREATE UNIQUE INDEX i ON shop.t (id);";
    assert_eq!(keys_and_nullable(ddl).0, json!([[0]]));
}

#[test]
fn a_constraint_using_an_index_takes_the_index_of_that_exact_name() {
    // `"Ix"` and `ix` are two indexes.
    let ddl = r#"CREATE TABLE t (id integer NOT NULL, a integer, b integer); CREATE UNIQUE INDEX "ix" ON t (b);
                 CREATE UNIQUE INDEX "Ix" ON t (a); ALTER TABLE t ADD CONSTRAINT t_pk PRIMARY KEY USING INDEX "Ix";"#;
    let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    assert_eq!(schema(&v, "t")["nullable"], json!([false, false, true]));
    assert_eq!(schema(&w, "t")["nullable"], json!([false, false, true]));
}

#[test]
fn a_constraint_using_an_index_takes_its_key() {
    let ddl = "CREATE TABLE t (id integer, a integer); CREATE UNIQUE INDEX i ON t (id); \
               ALTER TABLE t ADD CONSTRAINT t_pk PRIMARY KEY USING INDEX i;";
    assert_eq!(keys_and_nullable(ddl), (json!([[0]]), json!([false, true])), "a primary key is NOT NULL");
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
    // The trigger's table is found as a reference finds it. A DDL that drops the trigger, or the
    // table with it, is not read.
    let [(q0, q1), ..] = dml("t");
    refused(&trigger("public.t"), &q0, &q1, TRIGGER);
    refused(&format!("{} DROP TRIGGER tr ON t;", trigger("t")), &q0, &q1, CHANGES);
    refused(
        &format!("{} DROP TABLE t; CREATE TABLE t (id integer PRIMARY KEY, a integer);", trigger("t")),
        &q0,
        &q1,
        CHANGES,
    );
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

#[test]
fn dml_on_a_table_tied_to_one_a_trigger_names_is_refused() {
    // Issue #540. A statement on a table writes the rows of the tables tied to it, and runs their
    // triggers: a partition's, those of a table that inherits, the partitioned table's.
    let f = "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql AS $$ begin return NEW; end $$";
    let trigger =
        |on: &str| format!("{f}; CREATE TRIGGER tr BEFORE INSERT OR UPDATE OR DELETE ON {on} FOR EACH ROW EXECUTE FUNCTION f();");
    let dml = |t: &str| {
        [
            (format!("INSERT INTO {t} (id, a) VALUES (1, 1), (2, 2)"), format!("INSERT INTO {t} (id, a) VALUES (2, 2), (1, 1)")),
            (format!("UPDATE {t} SET a = 1 WHERE id = 1"), format!("UPDATE {t} SET a = 1 WHERE 1 = id")),
            (format!("DELETE FROM {t} WHERE a > 1"), format!("DELETE FROM {t} WHERE 1 < a")),
        ]
    };
    let other = "CREATE TABLE u (id integer PRIMARY KEY, a integer)";
    let partitioned = "CREATE TABLE t (id integer, a integer) PARTITION BY LIST (id); \
                       CREATE TABLE t1 PARTITION OF t FOR VALUES IN (1)";
    let families = [
        // A partition's trigger, and one two levels down.
        (partitioned.to_string(), "t1"),
        (
            format!(
                "{partitioned}; CREATE TABLE t2 PARTITION OF t FOR VALUES IN (2) PARTITION BY LIST (a); \
                 CREATE TABLE t2a PARTITION OF t2 FOR VALUES IN (1)"
            ),
            "t2a",
        ),
        // A table that inherits, by either statement.
        ("CREATE TABLE t (id integer, a integer); CREATE TABLE c () INHERITS (t)".to_string(), "c"),
        (
            "CREATE TABLE t (id integer, a integer); CREATE TABLE c (id integer, a integer); ALTER TABLE c INHERIT t"
                .to_string(),
            "c",
        ),
        // The partitioned table's, which a partition gets: `t` is the partition here.
        (
            "CREATE TABLE p (id integer, a integer) PARTITION BY LIST (id); CREATE TABLE t (id integer, a integer); \
             ALTER TABLE p ATTACH PARTITION t FOR VALUES IN (1)"
                .to_string(),
            "p",
        ),
    ];
    for (family, on) in &families {
        let ddl = format!("{family}; {other}; {}", trigger(on));
        for (q0, q1) in dml("t") {
            refused(&ddl, &q0, &q1, TRIGGER);
        }
        // A table tied to neither is reduced, and so is `t` where the trigger is on that one.
        for (q0, q1) in dml("u") {
            lowered(&ddl, &q0, &q1);
        }
        let ddl = format!("{family}; {other}; {}", trigger("u"));
        for (q0, q1) in dml("t") {
            lowered(&ddl, &q0, &q1);
        }
    }
    // A rule, which the parser does not read, is found by its words.
    let [_, (q0, q1), _] = dml("t");
    let ddl = format!("{partitioned}; CREATE RULE r AS ON UPDATE TO t1 DO ALSO NOTIFY x;");
    expect_refusal(raw(&ddl, &q0, &q1), TRIGGER, &ddl);
    // Where the statement that ties two tables is not read, a trigger on any table may be on a
    // relative. Without a trigger, the same DDL changes nothing.
    let unread = "CREATE TABLE t (id integer, a integer) PARTITION BY LIST (id); \
                  CREATE TABLE t1 partition /* c */ of t FOR VALUES IN (1) WITH SOMETHING NEW";
    let ddl = format!("{unread}; {other}; {}", trigger("u"));
    expect_refusal(raw(&ddl, &q0, &q1), TRIGGER, &ddl);
    let ddl = format!("{unread}; {other};");
    raw(&ddl, &q0, &q1).unwrap_or_else(|e| panic!("{e}\n{ddl}"));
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
    let ddl = format!("{table}; ALTER TABLE t ADD COLUMN b integer WITH SOMETHING NEW;");
    expect_refusal(raw(&ddl, q[0], q[1]), UNREAD, &ddl);
    // One whose words are those of a move, a rename or a drop is refused, as a parsed one is.
    for moved in ["ALTER TABLE t SET SCHEMA s", "ALTER TABLE t RENAME TO u WITH SOMETHING NEW", "ALTER TABLE t DROP a WITH SOMETHING NEW"] {
        let ddl = format!("{table}; {moved};");
        expect_refusal(raw(&ddl, q[0], q[1]), CHANGES, &ddl);
    }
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
    // #352. `SELECT … INTO t` makes a table `t`, as `CREATE TABLE t AS` does. Not read at all, it
    // left the bare name to another schema's table and its key. In a schema file it is a query,
    // which may call anything, and the DDL is not read (#376); so is one with a query that makes
    // nothing, or a statement that writes rows.
    for ddl in [
        "CREATE TABLE s.t (id integer PRIMARY KEY, a integer); SELECT 1 AS id, 2 AS a INTO t;".to_string(),
        format!("{table}; SELECT 1 AS id, 2 AS a INTO TEMP t;"),
        format!("{table}; SELECT 1;"),
        format!("{table}; WITH x AS (SELECT 1 AS id) INSERT INTO t SELECT id, 2 FROM x;"),
    ] {
        expect_refusal(raw(&ddl, q[0], q[1]), ROWS, &ddl);
    }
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
    assert_eq!(key(&format!("{table}; ALTER INDEX i SET (fillfactor = 70) AND MORE;")), json!([]));
    // A rejected `ALTER TABLE` of a name no relation has may be about the index of that name.
    assert_eq!(key(&format!("{table}; ALTER TABLE i ADD COLUMN b integer WITH SOMETHING NEW;")), json!([]));
    assert_eq!(key(&format!("{table}; ALTER TABLE other ADD COLUMN b integer WITH SOMETHING NEW;")), json!([[0]]));
    // A rejected drop or rename of the index is a drop or a rename, and the DDL is not read.
    for gone in ["DROP INDEX CONCURRENTLY i", "ALTER TABLE i RENAME TO j WITH SOMETHING NEW", "ALTER INDEX i RENAME TO j AND MORE"] {
        let ddl = format!("{table}; {gone};");
        expect_refusal(raw(&ddl, q[0], q[1]), CHANGES, &ddl);
    }
    // An index on a partitioned table alone (`ON ONLY`) is rejected, and gives no key.
    assert_eq!(key("CREATE TABLE t (id integer NOT NULL, a integer); CREATE UNIQUE INDEX i ON ONLY t (id);"), json!([]));
}

#[test]
fn a_statement_that_calls_what_the_reader_does_not_know_carries_no_check_or_reference() {
    // #375. A `CHECK` or a `DEFAULT` runs when a row is written, and a `set_config` there turns
    // off the triggers that check the reference before they fire: Postgres keeps an order with no
    // customer. The statement is not one the reader follows whole, so the DDL carries its keys and
    // no `CHECK` or reference.
    let customers = "CREATE TABLE customers (id INTEGER PRIMARY KEY)";
    let orders = |extra: &str| {
        format!("CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id){extra})")
    };
    let q = [
        "SELECT id FROM orders o WHERE NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = o.cid)",
        "SELECT id FROM orders WHERE false",
    ];
    let carried = |ddl: &str| {
        lowered(ddl, q[0], q[1]).map(|v| {
            assert_eq!(schema(&v, "orders")["key"], json!([[0]]), "the key is read whatever is called\n{ddl}");
            schema(&v, "orders")["references"].as_array().map_or(0, Vec::len)
        })
    };
    const SET: &str = "set_config('session_replication_role', 'replica', false)";
    for ddl in [
        format!("{customers}; {};", orders(&format!(", CHECK ({SET} IS NOT NULL)"))),
        format!("{customers}; {};", orders(&format!(", tag TEXT DEFAULT {SET}"))),
        format!("{customers}; {}; ALTER TABLE orders ADD CONSTRAINT c CHECK ({SET} IS NOT NULL);", orders("")),
        // A function of the user's may do the same.
        format!("{customers}; {};", orders(", tag TEXT DEFAULT f()")),
        format!("{customers}; {};", orders(", tag TEXT DEFAULT public.lower('x')")),
        format!(r#"{customers}; {};"#, orders(r#", tag TEXT CHECK ("LOWER"(tag) = 'x')"#)),
        format!("{customers}; {};", orders(", n INTEGER GENERATED ALWAYS AS (f(id)) STORED")),
        format!("{customers}; {}; CREATE INDEX ON orders (f(cid));", orders("")),
    ] {
        assert_eq!(carried(&ddl), [0, 0], "{ddl}");
    }
    // What changes no setting and writes no row is still followed.
    for extra in [
        "",
        ", at TIMESTAMP DEFAULT now()",
        ", at TIMESTAMP DEFAULT pg_catalog.now()",
        ", at TIMESTAMP DEFAULT CURRENT_TIMESTAMP",
        ", u UUID DEFAULT gen_random_uuid()",
        ", u UUID DEFAULT uuid_generate_v4()",
        ", s TEXT CHECK (lower(s) <> 'x')",
    ] {
        let ddl = format!("{customers}; {};", orders(extra));
        assert_eq!(carried(&ddl), [1, 1], "{ddl}");
    }
}

#[test]
fn an_unquoted_session_keyword_is_not_read_as_a_column() {
    // #372. Unquoted, `current_role` is the session's role, whatever columns the table has; the
    // parser gave a name for it, and name resolution found the column, so the two queries of the
    // first pair below were one plan.
    const KEYWORD: &str = "which Postgres reads as the session's value";
    for kw in ["current_role", "current_schema", "system_user", "CURRENT_ROLE"] {
        let col = kw.to_ascii_lowercase();
        let ddl = format!(r#"CREATE TABLE t (id INTEGER PRIMARY KEY, owner TEXT NOT NULL, "{col}" TEXT NOT NULL);"#);
        for (a, b) in [
            (format!("SELECT id FROM t WHERE owner = {kw}"), format!(r#"SELECT id FROM t WHERE owner = "{col}""#)),
            (format!("SELECT {kw} FROM t"), "SELECT owner FROM t".to_string()),
            (format!("SELECT owner, count(*) FROM t GROUP BY owner, {kw}"), "SELECT owner, count(*) FROM t GROUP BY owner".into()),
            (format!("UPDATE t SET owner = {kw}"), "UPDATE t SET owner = 'x'".into()),
        ] {
            refused(&ddl, &a, &b, KEYWORD);
        }
    }
    // Quoted, it is the column, and after a `.` too; called, it is the function.
    let ddl = r#"CREATE TABLE t (id INTEGER PRIMARY KEY, owner TEXT NOT NULL, "current_role" TEXT NOT NULL);"#;
    lowered(ddl, r#"SELECT id FROM t WHERE owner = "current_role""#, "SELECT id FROM t");
    lowered(ddl, "SELECT id FROM t WHERE owner = t.current_role", "SELECT id FROM t");
    for r in both(ddl, "SELECT id FROM t WHERE owner = current_schema()", "SELECT id FROM t") {
        if let Err(e) = r {
            assert!(!e.to_string().contains(KEYWORD), "{e}");
        }
    }
    // The DDL is not asked: a `DEFAULT current_role` is the session's value, and a `CHECK` that
    // names one is not carried.
    lowered(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, owner TEXT NOT NULL DEFAULT current_role);",
        "SELECT id FROM t",
        "SELECT id FROM t WHERE true",
    );
    let ddl = r#"CREATE TABLE t (id INTEGER PRIMARY KEY, owner TEXT NOT NULL, "current_role" TEXT NOT NULL,
                 CHECK (owner = current_role));"#;
    for v in lowered(ddl, r#"SELECT id FROM t WHERE owner = "current_role""#, "SELECT id FROM t") {
        assert_eq!(schema(&v, "t")["violations"], Value::Null, "{v}");
    }
    // A `CHECK` on the quoted column is carried, as before.
    let ddl = ddl.replace("owner = current_role", r#"owner = "current_role""#);
    for v in lowered(&ddl, r#"SELECT id FROM t WHERE owner = "current_role""#, "SELECT id FROM t") {
        assert_eq!(schema(&v, "t")["violations"].as_array().map(Vec::len), Some(1), "{v}");
    }
}

#[test]
fn a_name_of_more_than_63_bytes_is_not_read() {
    // #370. Postgres cuts a name to its first 63 bytes, so the three tables below are one to it,
    // which the `DROP TABLE` drops, and three to the reader, which kept the first one's key.
    const LONG: &str = "which Postgres cuts to its first 63";
    let t = "t".repeat(63);
    let p = "CREATE TABLE p (id INTEGER PRIMARY KEY, a INTEGER);";
    let q = ["SELECT id FROM p", "SELECT DISTINCT id FROM p"];
    for ddl in [
        format!("CREATE TABLE {t}_a (id INTEGER PRIMARY KEY); DROP TABLE {t}_b; CREATE TABLE {t}_c (id INTEGER NOT NULL);"),
        format!("CREATE TABLE {t}_a (id INTEGER PRIMARY KEY); CREATE TABLE {t}_c (id INTEGER NOT NULL);"),
        format!(r#"CREATE TABLE "{t}_a" (id INTEGER PRIMARY KEY);"#),
        format!("{p} CREATE UNIQUE INDEX {t}_i ON p (a);"),
        format!("{p} ALTER TABLE p ADD CONSTRAINT {t}_u UNIQUE (a);"),
        // Bytes, not characters: 32 two-byte letters are 64 bytes.
        format!("{p} CREATE UNIQUE INDEX {} ON p (a);", "é".repeat(32)),
    ] {
        let long = format!("{t}_a");
        refused(&ddl, &format!("SELECT DISTINCT id FROM {long}"), &format!("SELECT id FROM {long}"), LONG);
        refused(&ddl, q[0], q[1], LONG);
    }
    // In the pair itself: a CTE whose name is the table's for the reader, and an alias.
    refused(p, &format!("WITH {t}_x AS (SELECT id FROM p) SELECT id FROM {t}_x"), q[0], LONG);
    refused(p, &format!("SELECT id AS {t}_x FROM p"), q[0], LONG);
    // A name of 63 bytes is read, and so is a long word in a string literal or a comment.
    let ddl = format!("CREATE TABLE {t} (id INTEGER PRIMARY KEY);");
    for v in lowered(&ddl, &format!("SELECT DISTINCT id FROM {t}"), &format!("SELECT id FROM {t}")) {
        assert_eq!(v["schemas"][0]["key"], json!([[0]]));
    }
    let ddl = format!("-- {t}_comment\nCREATE TABLE p (id INTEGER PRIMARY KEY, s TEXT DEFAULT '{t}_default');");
    lowered(&ddl, &format!("SELECT id FROM p WHERE s = '{t}_literal'"), q[0]);
}

#[test]
fn beside_a_schema_file_a_pair_file_holds_the_pair() {
    // #373. Beside `--ddl` the schema is the schema file's, and a statement of the pair file
    // before its two was dropped without a word: the `ALTER TABLE` here left `p` its key, and
    // `SELECT DISTINCT id` over it was `SELECT id`.
    const BESIDE: &str = "in the pair file beside --ddl";
    let schema_file = "CREATE TABLE p (id INTEGER PRIMARY KEY, a INTEGER);";
    let pair = "SELECT DISTINCT id FROM p;\nSELECT id FROM p;";
    let beside = |src: &str| lower_with_ddl(src, schema_file, CatalogSource::Declared);
    for before in [
        "ALTER TABLE p DROP CONSTRAINT p_pkey;",
        "SET search_path = s, public;",
        "DROP TABLE p; CREATE TABLE p (id integer, a integer);",
        "CREATE TEMP TABLE p (id integer, a integer);",
        "CREATE TABLE pg_temp.p (id integer, a integer);",
        "CREATE SCHEMA s; CREATE TABLE s.p (id integer, a integer);",
        "CREATE TABLE q (id integer);",
        "CREATE TABLE c (b integer) INHERITS (p);",
        "CREATE TABLE p AS SELECT 1 AS id, 2 AS a;",
        "CREATE INDEX i ON p (a);",
    ] {
        let src = format!("{before}\n{pair}");
        expect_refusal(beside(&src), BESIDE, &src);
    }
    // A query or a DML statement before the two is a third, which the count of the pair's
    // statements refuses.
    let src = format!("INSERT INTO p VALUES (7, 1), (8, 1);\n{pair}");
    expect_refusal(beside(&src), "expected 2 queries", &src);
    // A `CREATE TABLE` of a table the schema file declares is passed over: the schema file's
    // declaration, with its key, stands for it.
    let v = beside(&format!("CREATE TABLE p (id integer);\n{pair}")).unwrap();
    assert_eq!(schema(&v, "p")["key"], json!([[0]]));
    // The pair's own two statements, queries or DML, are the pair.
    beside(pair).unwrap();
    beside("INSERT INTO p (id) VALUES (1);\nINSERT INTO p (id) VALUES (1);").unwrap();
}

#[test]
fn a_query_or_a_dml_statement_in_a_schema_file_is_not_read() {
    // #376. In a schema file such a statement ran before the pair's. The first one here writes an
    // order with no customer, past the reference, since `session_replication_role = replica` turns
    // off the triggers that check it; the reader carried the reference all the same.
    let tables ="CREATE TABLE customers (id INTEGER PRIMARY KEY); \
                  CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id))";
    let q = [
        "SELECT id FROM orders o WHERE NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = o.cid)",
        "SELECT id FROM orders WHERE false",
    ];
    for after in [
        "SELECT set_config('session_replication_role', 'replica', false); INSERT INTO orders VALUES (1, 42); \
         SELECT set_config('session_replication_role', 'origin', false)",
        "INSERT INTO orders VALUES (1, 42)",
        "UPDATE orders SET cid = 42",
        "DELETE FROM customers",
        "WITH gone AS (DELETE FROM customers RETURNING id) SELECT count(*) FROM gone",
        "VALUES (1)",
        "TABLE orders",
        "SELECT 1",
        // A function may do what any statement does.
        "CREATE FUNCTION m() RETURNS void LANGUAGE sql AS $$ DELETE FROM customers $$; SELECT m()",
        // Rejected by the parser, and read off its first word.
        "INSERT INTO orders VALUES (1, 42) ON CONFLICT DO SOMETHING NEW",
        // Not the lone call `pg_dump` writes.
        "SELECT pg_catalog.setval('public.s', 1, false), 2",
        "SELECT pg_catalog.set_config('session_replication_role', 'replica', false)",
    ] {
        let ddl = format!("{tables}; {after};");
        expect_refusal(raw(&ddl, q[0], q[1]), ROWS, &ddl);
    }
    // What `pg_dump` writes is read: its search path, and a sequence's value.
    let dump = "CREATE TABLE public.t (id integer NOT NULL, a integer); CREATE SEQUENCE public.s; \
                ALTER TABLE ONLY public.t ADD CONSTRAINT t_pkey PRIMARY KEY (id)";
    for line in [
        "SELECT pg_catalog.set_config('search_path', '', false)",
        "SELECT set_config('search_path', '', false)",
        "SELECT pg_catalog.setval('public.s', 1, false)",
        "SELECT pg_catalog.setval('public.s', 42, true)",
    ] {
        let ddl = format!("{line}; {dump}; {line};");
        let v = raw(&ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1").unwrap_or_else(|e| panic!("{e}\n{ddl}"));
        assert_eq!(schema(&v, "public.t")["key"], json!([[0]]), "{ddl}");
    }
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
    ] {
        assert_eq!(constraints(ddl, "t").0, Value::Null, "{ddl}");
    }
    // A CHECK that a later statement drops or renames: the DDL is not read.
    for ddl in [
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT p CHECK (a > 0)); ALTER TABLE t DROP CONSTRAINT p;",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a > 0)); ALTER TABLE t DROP CONSTRAINT t_a_check;",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT p CHECK (a > 0)); ALTER TABLE t RENAME CONSTRAINT p TO r;",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, CONSTRAINT pos CHECK (a > 0));
         CREATE UNIQUE INDEX pos ON t (a); ALTER TABLE t DROP CONSTRAINT pos;",
    ] {
        not_read(ddl);
    }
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
fn a_check_is_carried_on_a_table_a_reference_reaches_from_a_scanned_one() {
    // `t` refers to `p`, which refers to `g`: a model of `t` holds rows of both, which must meet
    // their CHECKs (#414). `u` is reached from nothing the queries scan.
    let ddl = "CREATE TABLE g (id INTEGER PRIMARY KEY CHECK (id > 0));
               CREATE TABLE p (id INTEGER PRIMARY KEY CHECK (id > 0), g_id INTEGER REFERENCES g (id));
               CREATE TABLE t (id INTEGER PRIMARY KEY, p_id INTEGER REFERENCES p (id));
               CREATE TABLE u (id INTEGER PRIMARY KEY, b INTEGER CHECK (b > 0));";
    let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE p_id > 1");
    for v in [v, w] {
        assert_eq!(schema(&v, "p")["violations"].as_array().map(Vec::len), Some(1), "{v}");
        assert_eq!(schema(&v, "g")["violations"].as_array().map(Vec::len), Some(1), "{v}");
        assert_eq!(schema(&v, "u")["violations"], Value::Null, "{v}");
    }
}

#[test]
fn a_unique_that_may_be_null_reaches_the_plan_beside_the_keys() {
    // `key` holds the keys no column of which may be NULL, which every prover reads; `unique` the
    // rest, which only sqleq-cvc5 reads (#414).
    for (ddl, key, unique) in [
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER UNIQUE);", json!([[0]]), json!([[1]])),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL UNIQUE);", json!([[0], [1]]), Value::Null),
        ("CREATE TABLE t (id INTEGER NOT NULL, a INTEGER, UNIQUE (id, a));", json!([]), json!([[0, 1]])),
        ("CREATE TABLE t (id INTEGER, a INTEGER); CREATE UNIQUE INDEX ta ON t (a);", json!([]), json!([[1]])),
    ] {
        let [v, w] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
        for v in [v, w] {
            assert_eq!(schema(&v, "t")["key"], key, "{ddl}");
            assert_eq!(schema(&v, "t")["unique"], unique, "{ddl}");
        }
    }
}

/// The fewest rows that break each thing `ddl` says of `t` and the plan does not carry
/// (`left_out`), read both ways off a pair over `t(id, a)`.
fn lacks(ddl: &str) -> Vec<u64> {
    let [a, b] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
    let rows = |v: &Value| -> Vec<u64> {
        let left = schema(v, "t")["left_out"].as_array().cloned().unwrap_or_default();
        left.iter()
            .map(|l| {
                assert!(l["what"].as_str().is_some_and(|w| !w.is_empty()), "{ddl}: {l}");
                l["rows"].as_u64().unwrap()
            })
            .collect()
    };
    assert_eq!(rows(&a), rows(&b), "{ddl}");
    rows(&a)
}

#[test]
fn a_plan_names_nothing_it_lacks_when_it_carries_all_the_ddl_says() {
    for ddl in [
        "CREATE TABLE t (id INTEGER, a INTEGER);",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER UNIQUE CHECK (a > 0));",
        "CREATE TABLE t (id INTEGER NOT NULL, a INTEGER, UNIQUE (id, a), CHECK (a > id));",
        "CREATE TABLE t (id INTEGER, a INTEGER); CREATE UNIQUE INDEX ta ON t (a);
         ALTER TABLE t ADD CONSTRAINT positive CHECK (a > 0);",
        "CREATE TABLE p (id INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (id));",
        // Stated twice, carried once: one key holds the rows to both.
        "CREATE TABLE t (id INTEGER, a INTEGER UNIQUE); CREATE UNIQUE INDEX ta ON t (a);",
        // A key on some of a uniqueness's columns holds the rows to it.
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, UNIQUE (id, a) DEFERRABLE);",
        // An index that is not unique says nothing of the rows.
        "CREATE TABLE t (id INTEGER, a INTEGER); CREATE INDEX ta ON t (a) WHERE a > 0;",
    ] {
        assert_eq!(lacks(ddl), Vec::<u64>::new(), "{ddl}");
    }
}

/// One case for each way a constraint is lost between the DDL and the plan (#462). The plan says
/// so, with the fewest rows of the table that can break it: one for a `CHECK`, a `FOREIGN KEY` and
/// what holds a single row to something, two for a uniqueness.
#[test]
fn a_plan_names_each_constraint_of_the_ddl_it_does_not_carry() {
    for (ddl, rows) in [
        // A `CHECK` that reads the clock is not lowered ([`immutable_check`]).
        ("CREATE TABLE t (id INTEGER, a INTEGER, d DATE CHECK (d < CURRENT_DATE));", vec![1]),
        // `NOT VALID`: rows before it may break it, so it is no premise; the engine holds new rows to it.
        ("CREATE TABLE t (id INTEGER, a INTEGER); ALTER TABLE t ADD CONSTRAINT c CHECK (a > 0) NOT VALID;", vec![1]),
        // A statement the reader does not follow leaves no `CHECK` and no reference of any table.
        ("CREATE TABLE t (id INTEGER, a INTEGER CHECK (a > 0)); CREATE SCHEMA s;", vec![1]),
        // A deferrable key holds only at the end of a transaction.
        ("CREATE TABLE t (id INTEGER, a INTEGER UNIQUE DEFERRABLE);", vec![2]),
        ("CREATE TABLE t (id INTEGER, a INTEGER, UNIQUE (id, a) DEFERRABLE INITIALLY DEFERRED);", vec![2]),
        // Unique indexes that are no key of the table's columns.
        ("CREATE TABLE t (id INTEGER, a INTEGER); CREATE UNIQUE INDEX ta ON t (a) WHERE id > 0;", vec![2]),
        ("CREATE TABLE t (id INTEGER, a INTEGER); CREATE UNIQUE INDEX ta ON t ((a + 1));", vec![2]),
        ("CREATE TABLE t (id INTEGER, a TEXT); CREATE UNIQUE INDEX ta ON t (a text_pattern_ops);", vec![2]),
        // No key of anything: two rows that meet its condition are refused.
        ("CREATE TABLE t (id INTEGER, a INTEGER, EXCLUDE USING gist (a WITH =));", vec![2]),
        ("CREATE TABLE t (id INTEGER, a INTEGER); ALTER TABLE t ADD CONSTRAINT x EXCLUDE USING gist (a WITH =);", vec![2]),
        // Carried as a plain `UNIQUE`, which lets two NULLs stand.
        ("CREATE TABLE t (id INTEGER, a INTEGER, UNIQUE NULLS NOT DISTINCT (a));", vec![2]),
        ("CREATE TABLE t (id INTEGER, a INTEGER UNIQUE NULLS NOT DISTINCT);", vec![2]),
        // A partition holds only the rows within its bound.
        (
            "CREATE TABLE p (id INTEGER, a INTEGER) PARTITION BY LIST (a); CREATE TABLE t (id INTEGER, a INTEGER);
             ALTER TABLE ONLY p ATTACH PARTITION t FOR VALUES IN (1);",
            vec![1],
        ),
        // A reference between columns of a type whose `=` is not identity, and a deferrable one.
        (
            "CREATE TABLE p (id NUMERIC PRIMARY KEY); CREATE TABLE t (id INTEGER, a NUMERIC REFERENCES p (id));",
            vec![1],
        ),
        (
            "CREATE TABLE p (id INTEGER PRIMARY KEY);
             CREATE TABLE t (id INTEGER, a INTEGER REFERENCES p (id) DEFERRABLE);",
            vec![1],
        ),
        (
            "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER, a INTEGER);
             ALTER TABLE t ADD CONSTRAINT fk FOREIGN KEY (a) REFERENCES p (id) NOT VALID;",
            vec![1],
        ),
        // A domain's constraint, and a column computed from the others.
        ("CREATE DOMAIN positive AS INTEGER CHECK (VALUE > 0); CREATE TABLE t (id INTEGER, a positive);", vec![1]),
        ("CREATE TABLE t (id INTEGER, a INTEGER GENERATED ALWAYS AS (id + 1) STORED);", vec![1]),
        // Each of its rows is a partition's.
        ("CREATE TABLE t (id INTEGER, a INTEGER) PARTITION BY RANGE (id);", vec![1]),
        // Two of them, each named.
        ("CREATE TABLE t (id INTEGER, a INTEGER UNIQUE DEFERRABLE, d DATE CHECK (d < CURRENT_DATE));", vec![1, 2]),
    ] {
        assert_eq!(lacks(ddl), rows, "{ddl}");
    }
}

/// A statement the parser rejects that only adds a constraint loses the reader no fact, and the
/// engine holds the table's rows to it all the same (#462). Read from raw DDL: a pair file with
/// such a statement is refused whole.
#[test]
fn a_plan_names_a_constraint_of_a_statement_the_parser_rejects() {
    let lacks = |ddl: &str| -> Vec<u64> {
        let v = lower_with_ddl("SELECT id FROM t;\nSELECT id FROM t WHERE a > 1;", ddl, CatalogSource::Declared)
            .unwrap_or_else(|e| panic!("{e}\n{ddl}"));
        let left = schema(&v, "t")["left_out"].as_array().cloned().unwrap_or_default();
        left.iter().map(|l| l["rows"].as_u64().unwrap()).collect()
    };
    for ddl in [
        "CREATE TABLE t (id INTEGER, a INTEGER); ALTER TABLE ONLY t ADD CONSTRAINT u UNIQUE (a) WITH (fillfactor='90');",
        // A primary key's NOT NULL is one row's to break.
        "CREATE TABLE t (id INTEGER, a INTEGER); ALTER TABLE ONLY t ADD CONSTRAINT pk PRIMARY KEY (a) WITH (fillfactor='90');",
        "CREATE TABLE p (a INTEGER, b INTEGER, PRIMARY KEY (a, b)); CREATE TABLE t (id INTEGER, a INTEGER, b INTEGER);
         ALTER TABLE t ADD CONSTRAINT fk FOREIGN KEY (a, b) REFERENCES p (a, b) ON DELETE SET NULL (a);",
        // `NOT NULL` in a domain is beyond the parser, and a NULL in the column beyond the engine.
        "CREATE DOMAIN present AS INTEGER NOT NULL; CREATE TABLE t (id INTEGER, a present);",
    ] {
        assert_eq!(lacks(ddl), vec![1], "{ddl}");
    }
    // A unique index the parser rejects, and the primary key made of it.
    let ddl = "CREATE TABLE t (id INTEGER, a INTEGER); CREATE UNIQUE INDEX i ON ONLY t (a);
               ALTER TABLE t ADD CONSTRAINT pk PRIMARY KEY USING INDEX i;";
    assert!(lacks(ddl).contains(&1), "{ddl}: {:?}", lacks(ddl));
}

#[test]
fn a_plan_names_what_it_lacks_only_of_the_tables_a_model_holds() {
    // `u` is neither scanned nor reached by a reference the plan carries: a model holds no row of
    // it, so nothing is said of it. `p` is reached from `t`.
    let ddl = "CREATE TABLE p (id INTEGER PRIMARY KEY, d DATE CHECK (d < CURRENT_DATE));
               CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (id));
               CREATE TABLE u (id INTEGER PRIMARY KEY, d DATE CHECK (d < CURRENT_DATE));";
    for v in lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1") {
        assert_eq!(schema(&v, "t")["left_out"], Value::Null, "{v}");
        assert_eq!(schema(&v, "p")["left_out"].as_array().map(Vec::len), Some(1), "{v}");
        assert_eq!(schema(&v, "u")["left_out"], Value::Null, "{v}");
    }
    // Under an inferred catalog nothing the DDL says is carried, and the plan says that of every
    // table the DDL says something of. What a column's type holds counts (#470), so the table of
    // which nothing is said has a type that holds its values to nothing.
    let src = "CREATE TABLE t (id INTEGER, a INTEGER CHECK (a > 0)); CREATE TABLE u (id NUMERIC);
               SELECT t.id FROM t, u WHERE t.id <= u.id;
               SELECT t.id FROM t, u WHERE false;";
    let inferred = lower_with(src, CatalogSource::Inferred).unwrap();
    assert_eq!(schema(&inferred, "t")["left_out"].as_array().map(Vec::len), Some(1), "{inferred}");
    assert_eq!(schema(&inferred, "u")["left_out"], Value::Null, "{inferred}");
    // So is a table whose columns the reader lost, which only an inferred catalog reads at all,
    // and one the queries name without the schema the DDL declares it in.
    for ddl in [
        "CREATE TABLE t (id INTEGER, a INTEGER CHECK (a > 0)); ALTER TABLE t ADD COLUMN y INTEGER;",
        "CREATE TABLE p (id INTEGER, a INTEGER CHECK (a > 0)); CREATE TABLE t () INHERITS (p);",
        "CREATE TABLE s.t (id INTEGER, a INTEGER CHECK (a > 0));",
    ] {
        let v = lower_with_ddl("SELECT id FROM t;\nSELECT id FROM t WHERE a > 1;", ddl, CatalogSource::Inferred)
            .unwrap_or_else(|e| panic!("{e}\n{ddl}"));
        assert_eq!(schema(&v, "t")["left_out"].as_array().map(Vec::len), Some(1), "{ddl}: {v}");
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
        // a key added to the parent afterwards changes nothing
        "CREATE TABLE p (k INTEGER PRIMARY KEY, j INTEGER); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p ADD CONSTRAINT j_key UNIQUE (j);",
        // with no column list, the primary key, though an older unique index is on its columns
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX pix ON p (k); ALTER TABLE p ADD CONSTRAINT pk PRIMARY KEY (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p);",
    ] {
        let [v, _] = lowered(ddl, "SELECT id FROM t", "SELECT id FROM t WHERE a > 1");
        let refs = &schema(&v, "t")["references"];
        let parent = v["schemas"][refs[0]["table"].as_u64().unwrap() as usize]["name"].clone();
        assert_eq!(parent, json!("p"), "{ddl}");
        assert_eq!(constraints(ddl, "t").1, reference, "{ddl}");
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
        // a trigger, and triggers off on either side
        "CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TRIGGER a BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION keep();",
        "ALTER TABLE t DISABLE TRIGGER USER;",
        "ALTER TABLE p DISABLE TRIGGER ALL; ALTER TABLE p ENABLE TRIGGER ALL;",
        // a setting, in any spelling, and row security
        "SET session_replication_role = \"replica\";",
        "SET session_replication_role = E'replica';",
        "SET standard_conforming_strings = off;",
        "ALTER TABLE t ENABLE ROW LEVEL SECURITY;",
        // a partition, inheritance, a domain, a function, a view
        "CREATE TABLE q (id INTEGER NOT NULL, a INTEGER) PARTITION BY LIST (id);",
        "CREATE TABLE c () INHERITS (p);",
        "CREATE DOMAIN dom AS INTEGER;",
        "CREATE FUNCTION abs(integer) RETURNS integer LANGUAGE sql AS 'SELECT 1';",
        "CREATE VIEW w AS SELECT 1 AS x;",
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
fn a_ddl_that_drops_a_key_a_reference_stands_on_is_not_read() {
    // Postgres ties a reference to the first index made on its columns, by an order of its own
    // within one statement, and drops the reference with that index. The reader followed that by
    // a rule of its own, and #374 is where it went wrong. Each of these is refused instead.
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
        // the same in Postgres's order, where the reader lost a reference Postgres kept
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT u UNIQUE (k)); ALTER TABLE p ADD CONSTRAINT v UNIQUE (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p DROP CONSTRAINT v;",
        // the reference dropped, by name or by a name the reader does not know
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CONSTRAINT r REFERENCES p (k)); ALTER TABLE t DROP CONSTRAINT r;",
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE t DROP CONSTRAINT t_a_fkey;",
        // the parent dropped, or renamed
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); DROP TABLE p CASCADE;",
        "CREATE TABLE p (k INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p RENAME TO q; CREATE TABLE p (k INTEGER PRIMARY KEY);",
        // the parent's key dropped and made again, as a constraint or as an index
        "CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT pk PRIMARY KEY (k));
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         ALTER TABLE p DROP CONSTRAINT pk CASCADE; ALTER TABLE p ADD CONSTRAINT pk PRIMARY KEY (k);",
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         DROP INDEX pix CASCADE; CREATE UNIQUE INDEX pix ON p (k);",
        // an index under an operator class, which the provers take no key from, dropped
        "CREATE TABLE p (k INTEGER NOT NULL); CREATE UNIQUE INDEX px ON p (k int4_ops); CREATE UNIQUE INDEX pix ON p (k);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k));
         DROP INDEX px CASCADE;",
        // a trigger there when the reference is made, dropped after
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE FUNCTION keep() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$;
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER);
         CREATE TRIGGER keep BEFORE DELETE ON t FOR EACH ROW EXECUTE FUNCTION keep();
         ALTER TABLE t ADD CONSTRAINT r FOREIGN KEY (a) REFERENCES p (k) ON DELETE CASCADE; DROP TRIGGER keep ON t;",
    ] {
        not_read(ddl);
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
        // a parent whose columns the reader no longer knows
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); ALTER TABLE p ADD COLUMN z INTEGER;",
        // a text reference under a column collation, whose `=` need not be identity
        "CREATE TABLE p (k TEXT COLLATE \"C\" PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT COLLATE \"C\" REFERENCES p (k));",
        // a table another inherits from: its children's rows hold no reference
        "CREATE TABLE p (k INTEGER PRIMARY KEY);
         CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (k)); CREATE TABLE c () INHERITS (t);",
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

/// What `t.c`'s declared type holds, as the plan says it of a pair that reads the table: the
/// entry of `"limits"` for the second column of `t (id INTEGER, c <ty>)`, without its `column`.
fn limit_of_column(prelude: &str, ty: &str) -> Value {
    let ddl = format!("{prelude}CREATE TABLE t (id INTEGER, c {ty});");
    let [pair, raw] = lowered(&ddl, "SELECT id FROM t", "SELECT id FROM t WHERE id > 0");
    assert_eq!(schema(&pair, "t")["limits"], schema(&raw, "t")["limits"], "{ddl}");
    let limits = schema(&pair, "t")["limits"].as_array().cloned().unwrap_or_default();
    // `id` is an INTEGER, and says so, whatever `c` is.
    assert_eq!(limits.first(), Some(&json!({ "column": 0, "bits": 32 })), "{ddl}");
    let mut of_c = limits.into_iter().filter(|l| l["column"] == 1);
    let entry = of_c.next().map_or(Value::Null, |mut l| {
        l.as_object_mut().unwrap().remove("column");
        l
    });
    assert_eq!(of_c.next(), None, "{ddl}");
    entry
}

/// The plan says what each column's declared type holds of the values its type in the plan has
/// (#470): a `numeric`'s precision and scale, a `varchar`'s length, an integer's width. The IR's
/// `REAL`, `VARCHAR` and `INTEGER` say none of it, and sqleq-cvc5 took `19/4` for a
/// `NUMERIC(2,0)` column, which PostgreSQL stores as 5.
#[test]
fn a_plan_says_what_each_columns_declared_type_holds() {
    for (ty, expected) in [
        ("NUMERIC(2,0)", json!({ "numeric": [2, 0] })),
        ("NUMERIC(8, 2)", json!({ "numeric": [8, 2] })),
        ("DECIMAL(8,2)", json!({ "numeric": [8, 2] })),
        ("DEC(8,2)", json!({ "numeric": [8, 2] })),
        ("numeric(5)", json!({ "numeric": [5, 0] })),
        ("NUMERIC(1000, 1000)", json!({ "numeric": [1000, 1000] })),
        ("VARCHAR(8)", json!({ "length": 8 })),
        ("CHARACTER VARYING(8)", json!({ "length": 8 })),
        ("CHAR VARYING(8)", json!({ "length": 8 })),
        ("SMALLINT", json!({ "bits": 16 })),
        ("INT2", json!({ "bits": 16 })),
        ("SMALLSERIAL", json!({ "bits": 16 })),
        ("INT", json!({ "bits": 32 })),
        ("INTEGER", json!({ "bits": 32 })),
        ("INT4", json!({ "bits": 32 })),
        ("SERIAL", json!({ "bits": 32 })),
        ("BIGINT", json!({ "bits": 64 })),
        ("INT8", json!({ "bits": 64 })),
        ("BIGSERIAL", json!({ "bits": 64 })),
        // A type that holds its values to nothing the plan could say: every number, every string.
        ("NUMERIC", Value::Null),
        ("DECIMAL", Value::Null),
        ("VARCHAR", Value::Null),
        ("TEXT", Value::Null),
        // And one whose values the plan's type is not the limit's: opaque, or a type of its own.
        ("DOUBLE PRECISION", Value::Null),
        ("NUMERIC(8,2)[]", Value::Null),
        ("BOOLEAN", Value::Null),
        ("DATE", Value::Null),
        ("CHAR(3)", Value::Null),
        // A precision PostgreSQL has not got is not one it holds a column to.
        ("NUMERIC(1001)", Value::Null),
        ("NUMERIC(0)", Value::Null),
    ] {
        assert_eq!(limit_of_column("", ty), expected, "{ty}");
    }
    // A domain's column holds what the domain's type does, through a domain over a domain.
    let domains = "CREATE DOMAIN price AS NUMERIC(8,2); CREATE DOMAIN sale AS price; CREATE DOMAIN code AS VARCHAR(4);\n";
    assert_eq!(limit_of_column(domains, "price"), json!({ "numeric": [8, 2] }));
    assert_eq!(limit_of_column(domains, "sale"), json!({ "numeric": [8, 2] }));
    assert_eq!(limit_of_column(domains, "code"), json!({ "length": 4 }));
}

/// A scale below zero, which PostgreSQL 15 reads: the hundreds. Only raw DDL is read a statement
/// at a time, so it is the reading that is asked.
#[test]
fn a_numeric_scale_below_zero_is_read_where_the_parser_reads_it() {
    let ddl = "CREATE TABLE t (id INTEGER, c NUMERIC(3, -2));";
    match lower_with_ddl("SELECT id FROM t;\nSELECT id FROM t WHERE id > 0;", ddl, CatalogSource::Declared) {
        Ok(v) => {
            let limits = schema(&v, "t")["limits"].as_array().cloned().unwrap_or_default();
            assert!(limits.contains(&json!({ "column": 1, "numeric": [3, -2] })), "{limits:?}");
        }
        // A parser that does not read it leaves the table unread, and says nothing of it.
        Err(e) => assert!(e.to_string().contains('t'), "{e}"),
    }
}

/// A limit is said of the tables a model holds, and of the columns as the DDL declares them. A
/// table no query reads has none in the plan. Under an inferred catalog the plan's columns are
/// the ones the queries name, typed by their use, so no limit is carried and the table is one the
/// plan lacks something of, as it is for a constraint (#462).
#[test]
fn a_limit_is_said_of_the_tables_a_model_holds_and_of_none_under_an_inferred_catalog() {
    let ddl = "CREATE TABLE t (id INTEGER, c NUMERIC(2,0)); CREATE TABLE u (id SMALLINT, s VARCHAR(3));";
    let [v, _] = lowered(ddl, "SELECT c FROM t", "SELECT c FROM t WHERE c > 4");
    assert_eq!(schema(&v, "t")["limits"], json!([{ "column": 0, "bits": 32 }, { "column": 1, "numeric": [2, 0] }]));
    assert_eq!(schema(&v, "u")["limits"], Value::Null);
    assert_eq!(schema(&v, "t")["left_out"], Value::Null);
    let inferred = lower_with_ddl("SELECT c FROM t;\nSELECT c FROM t WHERE c > 4;", ddl, CatalogSource::Inferred)
        .unwrap_or_else(|e| panic!("{e}"));
    let t = schema(&inferred, "t");
    assert_eq!(t["limits"], Value::Null);
    assert_eq!(t["left_out"].as_array().map(Vec::len), Some(1), "{t}");
    // A table whose types hold their values to nothing is said nothing of.
    let free = "CREATE TABLE t (id TEXT, c NUMERIC);";
    let inferred = lower_with_ddl("SELECT c FROM t;\nSELECT c FROM t WHERE c > 4;", free, CatalogSource::Inferred)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(schema(&inferred, "t")["left_out"], Value::Null);
}

/// A limit is asserted of every row, so it is read through a domain only where the column's type
/// can be nothing but that domain (#470). `Domains::resolve` goes by the last part of a name:
/// `CREATE DOMAIN s1.status AS varchar(1)` beside `CREATE TYPE status AS ENUM ('active', 'off')`
/// made a column `status` a string of one character, and `a = 'active'` was proved to return no
/// row. Such a column has no limit, and the plan says it lacks one.
#[test]
fn a_limit_is_read_through_a_domain_only_where_the_name_is_no_other_types() {
    // The domain, and a domain over it.
    assert_eq!(limit_of_column("CREATE DOMAIN amount AS NUMERIC(8,2); ", "amount"), json!({ "numeric": [8, 2] }));
    let over = "CREATE DOMAIN amount AS NUMERIC(8,2); CREATE DOMAIN price AS amount; ";
    assert_eq!(limit_of_column(over, "price"), json!({ "numeric": [8, 2] }));
    // A bare `serial` is an integer with a sequence before PostgreSQL looks any type up.
    assert_eq!(limit_of_column("CREATE DOMAIN serial AS SMALLINT; ", "serial"), json!({ "bits": 32 }));
    for (prelude, ty) in [
        // Another type of the name, in whatever schema: the engine may resolve the column to it.
        ("CREATE SCHEMA s1; CREATE DOMAIN s1.status AS VARCHAR(1); CREATE TYPE status AS ENUM ('active', 'off'); ", "status"),
        ("CREATE DOMAIN status AS VARCHAR(1); CREATE TYPE s1.status AS ENUM ('active', 'off'); ", "status"),
        ("CREATE DOMAIN status AS VARCHAR(1); CREATE TABLE s1.status (x INTEGER); ", "status"),
        // A name the column does not spell as the domain was created: with a schema, or in another case.
        ("CREATE DOMAIN status AS VARCHAR(1); ", "public.status"),
        ("CREATE DOMAIN s1.status AS VARCHAR(1); ", "status"),
        ("CREATE DOMAIN \"Status\" AS VARCHAR(1); ", "status"),
        // One step of two that is not known.
        ("CREATE DOMAIN s1.code AS VARCHAR(1); CREATE DOMAIN status AS code; ", "status"),
    ] {
        let ddl = format!("{prelude}CREATE TABLE t (id INTEGER, c {ty});");
        for v in lowered(&ddl, "SELECT id FROM t", "SELECT id FROM t WHERE id > 0") {
            let t = schema(&v, "t");
            assert_eq!(t["limits"], json!([{ "column": 0, "bits": 32 }]), "{ddl}");
            assert!(t["left_out"].to_string().contains("may be a domain's or another's"), "{ddl}: {t}");
        }
    }
}

/// A statement that alters a partitioned table alters its partitions with it, and the reader
/// follows no statement from a table to its partitions. A partition attached before kept the
/// `varchar(2)` its parent was altered away from, and what a `varchar(2)` holds was asserted of
/// its rows (#470); it kept a `NOT NULL` its parent dropped the same way. So it is no longer read
/// once such a statement comes, and a pair over it is refused under the declared catalog.
#[test]
fn a_partition_is_not_read_once_its_parent_is_altered() {
    let attached = "CREATE TABLE p (k INTEGER, a VARCHAR(2) NOT NULL) PARTITION BY LIST (k);
                    CREATE TABLE c (k INTEGER, a VARCHAR(2) NOT NULL);
                    ALTER TABLE p ATTACH PARTITION c DEFAULT;";
    let (q0, q1) = ("SELECT a FROM c", "SELECT a FROM c WHERE k > 0");
    let read = |ddl: &str| {
        for v in lowered(ddl, q0, q1) {
            let c = schema(&v, "c");
            assert_eq!(c["limits"], json!([{ "column": 0, "bits": 32 }, { "column": 1, "length": 2 }]), "{ddl}");
            assert_eq!(c["nullable"], json!([true, false]), "{ddl}");
            // Its bound, which the plan does not carry.
            assert_eq!(c["left_out"].as_array().map(Vec::len), Some(1), "{ddl}: {c}");
        }
    };
    read(attached);
    // What only adds a fact, or changes nothing that is read, leaves the partition as it was read.
    for more in [
        "ALTER TABLE p ADD CONSTRAINT positive CHECK (k > 0);",
        "ALTER TABLE p ALTER COLUMN k SET NOT NULL;",
        "ALTER TABLE p OWNER TO someone;",
        "CREATE TABLE d (k INTEGER, a VARCHAR(2) NOT NULL); ALTER TABLE p ATTACH PARTITION d FOR VALUES IN (1);",
    ] {
        read(&format!("{attached} {more}"));
    }
    for more in [
        "ALTER TABLE p ALTER COLUMN a TYPE VARCHAR(9);",
        "ALTER TABLE p ALTER COLUMN a DROP NOT NULL;",
        "ALTER TABLE p ALTER COLUMN a SET DEFAULT 'x';",
        "ALTER TABLE p ADD COLUMN b INTEGER;",
    ] {
        let ddl = format!("{attached} {more}");
        for r in both(&ddl, q0, q1) {
            assert!(matches!(r, Err(FrontendError::Unsupported(_) | FrontendError::Schema(_))), "{ddl}: {r:?}");
        }
    }
    // Through a partition that is itself partitioned.
    let nested = "CREATE TABLE p (k INTEGER, a VARCHAR(2)) PARTITION BY LIST (k);
                  CREATE TABLE m (k INTEGER, a VARCHAR(2)) PARTITION BY LIST (k);
                  CREATE TABLE c (k INTEGER, a VARCHAR(2));
                  ALTER TABLE m ATTACH PARTITION c DEFAULT;
                  ALTER TABLE p ATTACH PARTITION m DEFAULT;
                  ALTER TABLE p ALTER COLUMN a TYPE VARCHAR(9);";
    for r in both(nested, q0, q1) {
        assert!(matches!(r, Err(FrontendError::Unsupported(_) | FrontendError::Schema(_))), "{r:?}");
    }
    // Each partition is within its bound, the second attached as the first is.
    let two = "CREATE TABLE p (k INTEGER, a INTEGER) PARTITION BY LIST (k);
               CREATE TABLE b (k INTEGER, a INTEGER); CREATE TABLE c (k INTEGER, a INTEGER);
               ALTER TABLE p ATTACH PARTITION b FOR VALUES IN (1);
               ALTER TABLE p ATTACH PARTITION c FOR VALUES IN (2);";
    for v in lowered(two, q0, q1) {
        assert_eq!(schema(&v, "c")["left_out"].as_array().map(Vec::len), Some(1), "{v}");
    }
    // And once, where the DDL does not declare the table it is attached to.
    let orphan = "CREATE TABLE c (k INTEGER, a INTEGER); ALTER TABLE p ATTACH PARTITION c DEFAULT;";
    for v in lowered(orphan, q0, q1) {
        assert_eq!(schema(&v, "c")["left_out"].as_array().map(Vec::len), Some(1), "{v}");
    }
}

/// The same of a type made by a statement the parser rejects, which only raw DDL carries: a
/// `CREATE TYPE` by its words, a relation by its name. A rejected statement that makes no type
/// leaves a domain's limit where it was.
#[test]
fn a_statement_the_parser_rejects_may_make_a_type_of_a_domains_name() {
    let limits = |ddl: &str| -> Value {
        let v = lower_with_ddl("SELECT id FROM t;\nSELECT id FROM t WHERE id > 0;", ddl, CatalogSource::Declared)
            .unwrap_or_else(|e| panic!("{e}\n{ddl}"));
        schema(&v, "t")["limits"].clone()
    };
    let domain = "CREATE DOMAIN \"Status\" AS VARCHAR(1); CREATE TABLE t (id INTEGER, c \"Status\");";
    let both = json!([{ "column": 0, "bits": 32 }, { "column": 1, "length": 1 }]);
    let id_alone = json!([{ "column": 0, "bits": 32 }]);
    assert_eq!(limits(domain), both);
    // The parser reads no `CREATE TYPE .. AS RANGE`, and no `INCLUDING` in a `LIKE`.
    assert_eq!(limits(&format!("CREATE TYPE status AS RANGE (subtype = integer); {domain}")), id_alone);
    assert_eq!(limits(&format!("CREATE TABLE o (x INTEGER); CREATE TABLE status (LIKE o INCLUDING ALL); {domain}")), id_alone);
    // Another name, and a statement that makes no type.
    assert_eq!(limits(&format!("CREATE TYPE span AS RANGE (subtype = integer); {domain}")), both);
    assert_eq!(limits(&format!("{domain} ALTER TABLE t ADD CONSTRAINT u UNIQUE (id) WITH (fillfactor='90');")), both);
}
