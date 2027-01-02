// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Lowering: SQL AST -> the prover's `Relation`/`Expr` IR (as `serde_json::Value`).
//!
//! Columns are lowered to absolute de-Bruijn indices (see [`crate::scope`]). Every clause that would
//! change the result and that we cannot lower faithfully is *refused* (returns `Err`) rather than
//! lowered best-effort — this is what preserves soundness end-to-end.

use std::collections::HashMap;
use std::ops::ControlFlow;

use serde_json::{json, Value};
use sqlparser::ast::visit_expressions;
use sqlparser::ast::{
    AccessExpr, BinaryOperator, Distinct, DuplicateTreatment, Expr, InTarget, Function, FunctionArg, FunctionArgExpr,
    FunctionArgumentList, FunctionArguments, GroupByExpr, JoinConstraint, JoinOperator, OrderBy,
    ObjectName, Query,
    Select, SelectItem, SelectItemQualifiedWildcardKind, SetExpr, SetOperator, SetQuantifier,
    Subscript, TableFactor, TableWithJoins, UnaryOperator, Value as SqlValue, Values,
};

use crate::ByDialect;
use crate::catalog::{obj_name, Catalog, FnDecl};
use crate::error::{schema, unsupported, Result};
use crate::scope::{is_unnamed, nameless, unnamed, Binding, Scope};
use crate::types::*;

/// Output columns of a (sub)query: `(name, prover type)`.
type OutCols = Vec<(String, String)>;

/// Functions declared by the `declare ... function` DSL, keyed by uppercased name.
type Fns = HashMap<String, FnDecl>;

/// The aggregates the prover models natively, and whose SQL semantics skip NULL inputs.
///
/// Both halves of that sentence are load-bearing and neither is negotiable, which is why
/// [`OPAQUE_AGGS`] is a separate list rather than more entries here: `ignoreNulls` and the `FILTER`
/// rewrite are both gated on membership, and both are only correct for a null-skipping aggregate the
/// prover actually interprets.
const BUILTIN_AGGS: [&str; 5] = ["COUNT", "SUM", "AVG", "MIN", "MAX"];

/// Aggregates the prover does not model, lowered as *uninterpreted aggregate* symbols — exactly what
/// a `declare aggregate function` line produces, without needing the line — paired with the type
/// they return.
///
/// SOUNDNESS GUARD. An aggregate on none of the lists here matches nothing: [`is_agg_call`] says no,
/// the query never takes the Group path, and the call is lowered as an ordinary per-row scalar. That
/// turns the one row an aggregate without `GROUP BY` returns into one row per input row — a
/// cardinality mis-lowering of the same class as [`SET_RETURNING_FUNCTIONS`], reached from the other side — and
/// it is a false-proof channel: `SELECT count(*) FROM (SELECT var_pop(a) FROM t) q` returns 1 on an
/// empty `t`, and `SELECT count(*) FROM t` returns 0, yet the per-row reading made the two one query.
///
/// So every built-in Postgres aggregate is classified, and none is left to the scalar path: the
/// prover-native five are [`BUILTIN_AGGS`]; the ones whose result the bag of input values determines
/// are here; the ones it does not determine are [`ORDER_SENSITIVE_AGGS`] and [`UNMODELLED_AGGS`],
/// both refused. (An aggregate a user defines and the input does not declare is still a name nobody
/// can tell from a function's; see [`contains_agg`].)
///
/// An uninterpreted aggregate symbol is a *function of the bag*, so an entry here must be one:
/// `bool_or` and `bit_or` fold with an operation that is commutative, associative and idempotent,
/// `range_agg` and `range_intersect_agg` with union and intersection, and the statistical ones are
/// functions of sums over the bag -- exact sums over `numeric` and the integers. Over floating-point
/// input those sums round, and the rounding depends on the order the rows arrive in, so a call that
/// adds in floating point is refused instead ([`FLOAT_SUMMING_AGGS`], [`FLOAT_ONLY_AGGS`]).
///
/// The return types are Postgres's own where it has one: `bool_or`/`bool_and`/`every` return
/// `boolean`, `regr_count` returns `bigint`, and `corr`, `covar_*` and the other `regr_*` return
/// `double precision`, whatever they are given. Where the type follows the argument (`bit_and(int2)`
/// is `int2`, `var_pop(int)` is `numeric` and `var_pop(float8)` is `float8`, `range_agg` returns the
/// multirange of its range) the entry is [`UNDECLARED_RET`], opaque, for the reason that constant
/// gives. Null-handling is *not* asserted: `ignoreNulls` stays `false` and `FILTER` stays refused,
/// both of which are the incomplete-not-unsound direction.
///
/// The preprocessor refuses these instead, for a reason that does not apply here: sqlglot parses some
/// into dedicated node types that render as a plain call, so its downstream had no way to say
/// "aggregate". Nothing stops us saying it.
const OPAQUE_AGGS: [(&str, &str); 26] = [
    ("BOOL_OR", "BOOLEAN"),
    ("BOOL_AND", "BOOLEAN"),
    ("EVERY", "BOOLEAN"),
    ("BIT_AND", UNDECLARED_RET),
    ("BIT_OR", UNDECLARED_RET),
    ("BIT_XOR", UNDECLARED_RET),
    ("STDDEV", UNDECLARED_RET),
    ("STDDEV_POP", UNDECLARED_RET),
    ("STDDEV_SAMP", UNDECLARED_RET),
    ("VARIANCE", UNDECLARED_RET),
    ("VAR_POP", UNDECLARED_RET),
    ("VAR_SAMP", UNDECLARED_RET),
    ("CORR", "REAL"),
    ("COVAR_POP", "REAL"),
    ("COVAR_SAMP", "REAL"),
    ("REGR_AVGX", "REAL"),
    ("REGR_AVGY", "REAL"),
    ("REGR_COUNT", "INTEGER"),
    ("REGR_INTERCEPT", "REAL"),
    ("REGR_R2", "REAL"),
    ("REGR_SLOPE", "REAL"),
    ("REGR_SXX", "REAL"),
    ("REGR_SXY", "REAL"),
    ("REGR_SYY", "REAL"),
    ("RANGE_AGG", UNDECLARED_RET),
    ("RANGE_INTERSECT_AGG", UNDECLARED_RET),
];

/// Aggregates whose result is not determined by the bag of values they fold over.
///
/// SOUNDNESS GUARD, and the reason [`OPAQUE_AGGS`] cannot simply be extended with them.
///
/// An uninterpreted aggregate symbol is a *function of the bag*: the prover assumes nothing about
/// what it computes, but it does assume that feeding it equal bags gives equal results. That is what
/// makes `bool_or` safe up there — disjunction is commutative, associative and idempotent, so the bag
/// really does determine the answer.
///
/// These do not have that property. `array_agg(v)` over the bag `{a, b}` is `[a, b]` or `[b, a]`
/// depending on the order rows reach the aggregate, which SQL leaves unspecified and which the plan
/// decides; `string_agg` and the `json*_agg` family are the same. Modelling one as a function of the
/// bag therefore asserts an equality Postgres does not honour — and asserting *more* equalities than
/// reality is the unsound direction, because a rewrite that preserves the bag while changing the
/// order (join reordering, a different index) would come out provably equivalent when it is not.
///
/// The alternative is not "model them anyway": within bag semantics, where a relation has no order at
/// all, an order-sensitive aggregate is simply not expressible. Refusing is how that is said.
///
/// Refusing also fixes a second, independent defect these had while they were unlisted. Being absent
/// from both aggregate lists, [`is_agg_call`] said no, the query never took the Group path, and
/// `SELECT array_agg(v) FROM t` lowered to a *per-row scalar* over the scan — N output rows where SQL
/// returns exactly one. That is the [`OPAQUE_AGGS`] cardinality bug over again, and it was live: four
/// corpus cases lowered that way and all four proved. None of the four is a false verdict — each is a
/// `DISTINCT`-inside-`IN` rewrite that `normalize::strip_in_exists_distinct` makes reflexive, so both
/// sides carried the identical wrong shape and the theorem was `X ≡ X` — but that is luck, not a
/// property, and those four are exactly the reflexive pairs that measure no capability.
///
/// The preprocessor demotes these to `qa_*` aggregate symbols instead, which fixes the cardinality
/// and takes on the bag-determinism assumption. That is the trade being declined here.
///
/// The `_strict` and `_unique` variants of the `json*_agg` family are here with their base forms, and
/// so are the SQL/JSON spellings `json_arrayagg` and `json_objectagg`.
const ORDER_SENSITIVE_AGGS: [&str; 19] = [
    "ARRAY_AGG",
    "STRING_AGG",
    "GROUP_CONCAT",
    "LISTAGG",
    "JSON_AGG",
    "JSON_AGG_STRICT",
    "JSONB_AGG",
    "JSONB_AGG_STRICT",
    "JSON_OBJECT_AGG",
    "JSON_OBJECT_AGG_STRICT",
    "JSON_OBJECT_AGG_UNIQUE",
    "JSON_OBJECT_AGG_UNIQUE_STRICT",
    "JSONB_OBJECT_AGG",
    "JSONB_OBJECT_AGG_STRICT",
    "JSONB_OBJECT_AGG_UNIQUE",
    "JSONB_OBJECT_AGG_UNIQUE_STRICT",
    "JSON_ARRAYAGG",
    "JSON_OBJECTAGG",
    "XMLAGG",
];

/// Aggregates that add their inputs in floating point when one of them is a float, and whose result
/// then depends on the order the rows arrive in.
///
/// SOUNDNESS GUARD, for the reason [`ORDER_SENSITIVE_AGGS`] gives. Float addition rounds, so it is
/// not associative: `(1e20 + 1) + -1e20` is `0` and `(-1e20 + 1e20) + 1` is `1`. Over `real` or
/// `double precision`, `sum` and `avg` add the values in the order the rows reach the aggregate, and
/// the `stddev` and `var` family accumulate their sums the same way. A rewrite that keeps the bag and
/// changes the order -- the two branches of a `UNION ALL` swapped, a subquery's `ORDER BY` -- changes
/// the result, while the prover's `sum`, or an uninterpreted aggregate, is a function of the bag and
/// proves it unchanged. So a call to one of these over a float is refused, in aggregate position;
/// elsewhere an aggregate is refused anyway. Over `numeric` and the integer types each of them adds
/// exactly, and the bag determines the result.
///
/// Refused wherever it is lowered, never lifted because the two queries lowered to one plan: the
/// lowering drops a subquery's `ORDER BY` that no row slice reads, so two queries that sort the rows
/// they add in two orders lower to one plan.
const FLOAT_SUMMING_AGGS: [&str; 8] =
    ["SUM", "AVG", "STDDEV", "STDDEV_POP", "STDDEV_SAMP", "VARIANCE", "VAR_POP", "VAR_SAMP"];

/// Aggregates Postgres declares over `double precision` only, which compute in floating point whatever
/// they are given: an integer or `numeric` argument is converted to a float first. Refused wherever
/// they are lowered, as [`FLOAT_SUMMING_AGGS`] are over a float. `regr_count`, which counts, is not
/// here.
const FLOAT_ONLY_AGGS: [&str; 11] = [
    "CORR",
    "COVAR_POP",
    "COVAR_SAMP",
    "REGR_AVGX",
    "REGR_AVGY",
    "REGR_INTERCEPT",
    "REGR_R2",
    "REGR_SLOPE",
    "REGR_SXX",
    "REGR_SXY",
    "REGR_SYY",
];

/// The other built-in aggregates that are not a function of the bag of values they fold over, or that
/// cannot be called without a clause the lowering does not read.
///
/// SOUNDNESS GUARD, refused wherever a call is lowered, as [`ORDER_SENSITIVE_AGGS`] is and for the
/// same two reasons: in aggregate position the bag would be taken to determine the result, and in
/// scalar position, where these used to land, the cardinality is wrong outright.
///
/// * `any_value` returns an arbitrary one of its inputs, so two calls over one bag need not agree.
/// * `mode`, `percentile_cont` and `percentile_disc` are ordered-set aggregates, and `rank`,
///   `dense_rank`, `percent_rank` and `cume_dist` (without `OVER`) hypothetical-set ones: the values
///   they fold over are in `WITHIN GROUP (ORDER BY ...)`, which [`call_parts`] refuses anyway.
const UNMODELLED_AGGS: [&str; 8] = [
    "ANY_VALUE",
    "MODE",
    "PERCENTILE_CONT",
    "PERCENTILE_DISC",
    "RANK",
    "DENSE_RANK",
    "PERCENT_RANK",
    "CUME_DIST",
];

/// The built-in aggregates whose result neither the order their rows arrive in nor which member of a
/// class of values `=` calls equal arrives can change: `count` and `regr_count` count rows, and the
/// others fold booleans, integers or bit strings, whose `=` is identity, with an operation that is
/// commutative and associative.
///
/// SOUNDNESS GUARD for [`crate::normalize::strip_dead_order_by`], which reads it through
/// [`sees_row_order`]: an aggregate listed here wrongly would let an `ORDER BY` it sees be stripped as
/// dead. It lists the exceptions rather than the rule, so that an aggregate added to the lists above
/// is taken to see the order until someone shows it does not.
const ORDER_BLIND_AGGS: [&str; 8] =
    ["COUNT", "REGR_COUNT", "BOOL_AND", "BOOL_OR", "EVERY", "BIT_AND", "BIT_OR", "BIT_XOR"];

/// Whether `bare`, a call's unqualified name upper-cased, is a built-in aggregate whose result the
/// order its rows arrive in can change: every aggregate this module knows but the
/// [`ORDER_BLIND_AGGS`]. That is the [`ORDER_SENSITIVE_AGGS`] and the [`UNMODELLED_AGGS`]; the ones
/// that add in floating point ([`FLOAT_SUMMING_AGGS`], [`FLOAT_ONLY_AGGS`]), whose rounding follows
/// the order; and `min`, `max`, `range_agg` and `range_intersect_agg`, which keep one member of a
/// class of values `=` calls equal: Postgres's `max` over `2.0` and then `2.00` is `2.00`, and over
/// `2.00` and then `2.0` it is `2.0`.
///
/// [`crate::normalize::strip_dead_order_by`] has no types, so it cannot tell a `max` over integers
/// from one over `numeric`, nor a `sum` over a float from one over an integer, and takes every one of
/// these to read the order of the rows below it.
pub(crate) fn sees_row_order(bare: &str) -> bool {
    is_builtin_agg(bare) && !ORDER_BLIND_AGGS.contains(&bare)
}

/// Whether `bare`, a call's unqualified name upper-cased, is a built-in aggregate: one this module
/// lowers ([`is_known_agg`]) or one it refuses by name ([`ORDER_SENSITIVE_AGGS`],
/// [`UNMODELLED_AGGS`]).
fn is_builtin_agg(bare: &str) -> bool {
    is_known_agg(bare) || ORDER_SENSITIVE_AGGS.contains(&bare) || UNMODELLED_AGGS.contains(&bare)
}

/// Whether `f` is a call Postgres evaluates over the rows of a query level, and not from its
/// arguments alone: a window function, or an aggregate. An aggregate is a built-in one by its bare
/// name, whatever schema the call is written through (a name this cannot classify only blocks
/// more), one the input declared, a call with a `FILTER` or a `WITHIN GROUP`, and `GROUPING`.
///
/// SOUNDNESS GUARD for [`crate::normalize::unnest_in_to_any`], which takes an expression out of
/// the subquery it is written in. An aggregate with no column of an enclosing query in its
/// arguments is computed over the rows of the query it stands in, and so is a window function:
/// `count(*)` in `(SELECT unnest(ARRAY[count(*)]))` is 1, the one row of a `SELECT` with no `FROM`,
/// and taken out of that subquery it would count the rows of a group of the query around it.
pub(crate) fn reads_a_query_level(fns: &Fns, f: &Function) -> bool {
    let (full, bare) = fn_names(f);
    f.over.is_some()
        || f.filter.is_some()
        || !f.within_group.is_empty()
        || is_builtin_agg(&bare)
        || bare == "GROUPING"
        || crate::infer::is_agg_name(&bare)
        || fn_decl(fns, &full, &bare).is_some_and(|d| d.aggregate)
}

/// The functions Postgres declares `VOLATILE`: their result can differ between two calls with the
/// same arguments. Lowercase, as Postgres spells them, and sorted.
///
/// SOUNDNESS GUARD. Every other unknown call is modelled as an uninterpreted *function*, and the
/// whole force of that word is that equal arguments give equal results — which is what lets both
/// sides of a rewrite share one symbol. These do not have that property: `random()` twice is two
/// values, `nextval` advances a sequence, `clock_timestamp()` moves during the statement. Modelling
/// one as a function asserts an equality the database does not honour, so a pair that differs only
/// in how many times it calls one would come out equivalent. Lowering refuses every call to one, and
/// [`reflexive`](crate::reflexive) declines a pair where inlining a `WITH` binding would copy one.
///
/// The list is every function `pg_proc` marks volatile (`provolatile = 'v'`) in Postgres 17, plus the
/// volatile functions of the `pgcrypto` and `uuid-ossp` extensions, plus `uuidv4` and `uuidv7`
/// (Postgres 18) and the `pg_uuidv7` extension's `uuid_generate_v7`. Left out are the functions whose
/// result type no call in a query can produce (`trigger`, `event_trigger`, `internal` and the
/// `*_handler` types). It is matched on a call's unqualified name in any case, which can only refuse
/// more than Postgres would. It is a denylist all the same: a volatile function a user defines is a
/// name nobody can tell from any other.
///
/// Not to be confused with the statement-stable clocks — `now()`, `current_timestamp`,
/// `transaction_timestamp()`, `localtimestamp` — which are fixed for the duration of a statement and
/// so *are* faithful as shared constants. Postgres declares them `STABLE`, and they are absent here.
///
/// Public so that it is the one list of its kind: `sqleq-lean` reads it, and `sqleq-fuzz`, which
/// does not link this crate, keeps its skip pattern in step with it.
pub const VOLATILE_FUNCTIONS: &[&str] = &[
    "amvalidate", "array_sample", "array_shuffle", "binary_upgrade_add_sub_rel_state",
    "binary_upgrade_create_empty_extension", "binary_upgrade_logical_slot_has_caught_up",
    "binary_upgrade_replorigin_advance", "binary_upgrade_set_missing_value",
    "binary_upgrade_set_next_array_pg_type_oid", "binary_upgrade_set_next_heap_pg_class_oid",
    "binary_upgrade_set_next_heap_relfilenode", "binary_upgrade_set_next_index_pg_class_oid",
    "binary_upgrade_set_next_index_relfilenode",
    "binary_upgrade_set_next_multirange_array_pg_type_oid",
    "binary_upgrade_set_next_multirange_pg_type_oid", "binary_upgrade_set_next_pg_authid_oid",
    "binary_upgrade_set_next_pg_enum_oid", "binary_upgrade_set_next_pg_tablespace_oid",
    "binary_upgrade_set_next_pg_type_oid", "binary_upgrade_set_next_toast_pg_class_oid",
    "binary_upgrade_set_next_toast_relfilenode", "binary_upgrade_set_record_init_privs",
    "brin_desummarize_range", "brin_summarize_new_values", "brin_summarize_range",
    "clock_timestamp", "current_query", "currtid2", "currval", "cursor_to_xml",
    "cursor_to_xmlschema", "gen_random_bytes", "gen_random_uuid", "gen_salt",
    "gin_clean_pending_list", "lastval", "lo_close", "lo_creat", "lo_create", "lo_export",
    "lo_from_bytea", "lo_get", "lo_import", "lo_lseek", "lo_lseek64", "lo_open", "lo_put",
    "lo_tell", "lo_tell64", "lo_truncate", "lo_truncate64", "lo_unlink", "loread", "lowrite",
    "nextval", "pg_advisory_lock", "pg_advisory_lock_shared", "pg_advisory_unlock",
    "pg_advisory_unlock_all", "pg_advisory_unlock_shared", "pg_advisory_xact_lock",
    "pg_advisory_xact_lock_shared", "pg_available_wal_summaries", "pg_backup_start",
    "pg_backup_stop", "pg_blocking_pids", "pg_cancel_backend", "pg_collation_actual_version",
    "pg_control_checkpoint", "pg_control_init", "pg_control_recovery", "pg_control_system",
    "pg_copy_logical_replication_slot", "pg_copy_physical_replication_slot",
    "pg_create_logical_replication_slot", "pg_create_physical_replication_slot",
    "pg_create_restore_point", "pg_current_logfile", "pg_current_wal_flush_lsn",
    "pg_current_wal_insert_lsn", "pg_current_wal_lsn", "pg_database_collation_actual_version",
    "pg_database_size", "pg_drop_replication_slot", "pg_export_snapshot",
    "pg_extension_config_dump", "pg_get_backend_memory_contexts", "pg_get_multixact_members",
    "pg_get_shmem_allocations", "pg_get_wait_events", "pg_get_wal_replay_pause_state",
    "pg_get_wal_resource_managers", "pg_get_wal_summarizer_state", "pg_hba_file_rules",
    "pg_ident_file_mappings", "pg_import_system_collations", "pg_indexes_size", "pg_is_in_recovery",
    "pg_is_wal_replay_paused", "pg_isolation_test_session_is_blocked", "pg_jit_available",
    "pg_last_committed_xact", "pg_last_wal_receive_lsn", "pg_last_wal_replay_lsn",
    "pg_last_xact_replay_timestamp", "pg_lock_status", "pg_log_backend_memory_contexts",
    "pg_log_standby_snapshot", "pg_logical_emit_message", "pg_logical_slot_get_binary_changes",
    "pg_logical_slot_get_changes", "pg_logical_slot_peek_binary_changes",
    "pg_logical_slot_peek_changes", "pg_ls_archive_statusdir", "pg_ls_dir", "pg_ls_logdir",
    "pg_ls_logicalmapdir", "pg_ls_logicalsnapdir", "pg_ls_replslotdir", "pg_ls_tmpdir",
    "pg_ls_waldir", "pg_nextoid", "pg_notification_queue_usage", "pg_notify",
    "pg_partition_ancestors", "pg_partition_tree", "pg_prepared_xact", "pg_promote",
    "pg_read_binary_file", "pg_read_file", "pg_relation_size", "pg_reload_conf",
    "pg_replication_origin_advance", "pg_replication_origin_create", "pg_replication_origin_drop",
    "pg_replication_origin_progress", "pg_replication_origin_session_is_setup",
    "pg_replication_origin_session_progress", "pg_replication_origin_session_reset",
    "pg_replication_origin_session_setup", "pg_replication_origin_xact_reset",
    "pg_replication_origin_xact_setup", "pg_replication_slot_advance", "pg_rotate_logfile",
    "pg_safe_snapshot_blocking_pids", "pg_sequence_last_value", "pg_show_all_file_settings",
    "pg_show_replication_origin_status", "pg_sleep", "pg_sleep_for", "pg_sleep_until",
    "pg_stat_clear_snapshot", "pg_stat_file", "pg_stat_force_next_flush", "pg_stat_get_io",
    "pg_stat_get_recovery_prefetch", "pg_stat_get_xact_blocks_fetched",
    "pg_stat_get_xact_blocks_hit", "pg_stat_get_xact_function_calls",
    "pg_stat_get_xact_function_self_time", "pg_stat_get_xact_function_total_time",
    "pg_stat_get_xact_numscans", "pg_stat_get_xact_tuples_deleted",
    "pg_stat_get_xact_tuples_fetched", "pg_stat_get_xact_tuples_hot_updated",
    "pg_stat_get_xact_tuples_inserted", "pg_stat_get_xact_tuples_newpage_updated",
    "pg_stat_get_xact_tuples_returned", "pg_stat_get_xact_tuples_updated", "pg_stat_have_stats",
    "pg_stat_reset", "pg_stat_reset_replication_slot", "pg_stat_reset_shared",
    "pg_stat_reset_single_function_counters", "pg_stat_reset_single_table_counters",
    "pg_stat_reset_slru", "pg_stat_reset_subscription_stats", "pg_stop_making_pinned_objects",
    "pg_switch_wal", "pg_sync_replication_slots", "pg_table_size", "pg_tablespace_size",
    "pg_terminate_backend", "pg_total_relation_size", "pg_try_advisory_lock",
    "pg_try_advisory_lock_shared", "pg_try_advisory_xact_lock", "pg_try_advisory_xact_lock_shared",
    "pg_wal_replay_pause", "pg_wal_replay_resume", "pg_wal_summary_contents",
    "pg_xact_commit_timestamp", "pg_xact_commit_timestamp_origin", "pg_xact_status",
    "pgp_pub_encrypt", "pgp_pub_encrypt_bytea", "pgp_sym_encrypt", "pgp_sym_encrypt_bytea",
    "plpgsql_inline_handler", "plpgsql_validator", "query_to_xml", "query_to_xml_and_xmlschema",
    "query_to_xmlschema", "random", "random_normal", "set_config", "setseed", "setval", "timeofday",
    "ts_rewrite", "ts_stat", "txid_status", "uuid_generate_v1", "uuid_generate_v1mc",
    "uuid_generate_v4", "uuid_generate_v7", "uuidv4", "uuidv7",
];

/// Set-returning functions: the ones that expand one input row into *many* output rows.
///
/// Every other unknown function is lowered as an uninterpreted scalar, which is faithful because a
/// function is a function — whatever it computes, it computes one value and both queries get the
/// same symbol. These break that: `SELECT EXPLODE(a) FROM t` returns one row per array element, not
/// one per input row, so modelling the call as a scalar understates the cardinality. That is
/// invisible when both sides use it identically but not otherwise (`SELECT DISTINCT EXPLODE(a)`
/// against `SELECT EXPLODE(a)` would come out equal on a one-row table and are not), so they are
/// refused in scalar position rather than mis-modelled.
///
/// The list is every function PostgreSQL 17's `pg_catalog` marks as returning a set (`proretset`,
/// 83 names, read off a live catalog and checked against one by `tests/fuzz/postgres_engine.rs`),
/// the set-returning functions of the extensions it ships (`hstore`'s `each`, `skeys` and `svals`,
/// `tablefunc`, `dblink`, the inspection modules), and Spark's (`explode`, `posexplode`, `inline`).
/// It was fourteen names, and every other one was a scalar: `regexp_matches`, `string_to_table`,
/// `json_each`, `json_object_keys` (#322). No name is set-returning in one overload of the core
/// catalog and a scalar in another. It is matched on a call's unqualified name in any case, which
/// can only refuse more than Postgres would, and it is a denylist all the same: a set-returning
/// function a user defines is a name nobody can tell from any other.
///
/// Public, lower case and sorted, as [`VOLATILE_FUNCTIONS`] is.
pub const SET_RETURNING_FUNCTIONS: &[&str] = &[
    "aclexplode", "brin_page_items", "brin_revmap_data", "bt_multi_page_stats", "bt_page_items",
    "connectby", "crosstab", "crosstab2", "crosstab3", "crosstab4", "dblink", "dblink_fetch",
    "dblink_get_notify", "dblink_get_pkey", "dblink_get_result", "each", "explode",
    "explode_outer", "generate_series", "generate_subscripts", "gin_leafpage_items",
    "gist_page_items", "gist_page_items_bytea", "hash_bitmap_info", "hash_page_items",
    "heap_page_item_attrs", "heap_page_items", "inline", "inline_outer", "int_array_enum",
    "json_array_elements", "json_array_elements_text", "json_each", "json_each_text",
    "json_object_keys", "json_populate_recordset", "json_to_recordset", "jsonb_array_elements",
    "jsonb_array_elements_text", "jsonb_each", "jsonb_each_text", "jsonb_object_keys",
    "jsonb_path_query", "jsonb_path_query_tz", "jsonb_populate_recordset", "jsonb_to_recordset",
    "normal_rand", "pg_available_extension_versions", "pg_available_extensions",
    "pg_available_wal_summaries", "pg_buffercache_pages", "pg_buffercache_usage_counts",
    "pg_check_frozen", "pg_check_visible", "pg_config", "pg_cursor",
    "pg_event_trigger_ddl_commands", "pg_event_trigger_dropped_objects",
    "pg_extension_update_paths", "pg_freespace", "pg_get_backend_memory_contexts",
    "pg_get_catalog_foreign_keys", "pg_get_keywords", "pg_get_multixact_members",
    "pg_get_publication_tables", "pg_get_replication_slots", "pg_get_shmem_allocations",
    "pg_get_wait_events", "pg_get_wal_block_info", "pg_get_wal_records_info",
    "pg_get_wal_resource_managers", "pg_get_wal_stats", "pg_hba_file_rules",
    "pg_ident_file_mappings", "pg_listening_channels", "pg_lock_status",
    "pg_logical_slot_get_binary_changes", "pg_logical_slot_get_changes",
    "pg_logical_slot_peek_binary_changes", "pg_logical_slot_peek_changes",
    "pg_ls_archive_statusdir", "pg_ls_dir", "pg_ls_logdir", "pg_ls_logicalmapdir",
    "pg_ls_logicalsnapdir", "pg_ls_replslotdir", "pg_ls_tmpdir", "pg_ls_waldir",
    "pg_mcv_list_items", "pg_options_to_table", "pg_partition_ancestors", "pg_partition_tree",
    "pg_prepared_statement", "pg_prepared_xact", "pg_show_all_file_settings",
    "pg_show_all_settings", "pg_show_replication_origin_status", "pg_snapshot_xip",
    "pg_stat_get_activity", "pg_stat_get_backend_idset", "pg_stat_get_io",
    "pg_stat_get_progress_info", "pg_stat_get_recovery_prefetch", "pg_stat_get_slru",
    "pg_stat_get_subscription", "pg_stat_get_wal_senders", "pg_stat_statements",
    "pg_tablespace_databases", "pg_timezone_abbrevs", "pg_timezone_names", "pg_visibility",
    "pg_visibility_map", "pg_wal_summary_contents", "pgp_armor_headers", "pgrowlocks",
    "posexplode", "posexplode_outer", "postgres_fdw_get_connections", "regexp_matches",
    "regexp_split_to_table", "skeys", "ssl_extension_info", "string_to_table", "svals",
    "ts_debug", "ts_parse", "ts_stat", "ts_token_type", "txid_snapshot_xip", "unnest",
    "verify_heapam", "xpath_table",
];

/// The functions whose result is read off the *type* of their argument, and not off its value
/// alone (#320).
///
/// An unknown function is lowered as an uninterpreted one, which is faithful where equal arguments
/// give equal results. To the IR an `integer` and a `bigint` are one type, INTEGER, and `a = b`
/// makes the two columns one value; a cast between them is a cast between equal types, the
/// identity to a prover; and a column that `USING` merges from the two is either one. Postgres
/// keeps the width, and these read it:
///
/// * `to_hex`, `to_bin` and `to_oct` print a negative number in two's complement at the width of
///   its type: `to_hex(-1)` is `ffffffff` for an `integer` and `ffffffffffffffff` for a `bigint`;
/// * `pg_typeof`, `pg_collation_for`, `pg_column_size`, `pg_column_compression` and
///   `pg_column_toast_chunk_id` return the type, the collation, or how the value is stored. The
///   type is also what an expression makes of it: `pg_typeof(a + 0)` over a `smallint` is
///   `integer`.
///
/// So a call of one is refused, and where the two queries are one plan too: `to_hex(a)` over the
/// merged column of `USING (a)` and `to_hex(t.a)` are one plan, and two functions.
const TYPE_READERS: [&str; 8] = [
    "TO_HEX",
    "TO_BIN",
    "TO_OCT",
    "PG_TYPEOF",
    "PG_COLLATION_FOR",
    "PG_COLUMN_SIZE",
    "PG_COLUMN_COMPRESSION",
    "PG_COLUMN_TOAST_CHUNK_ID",
];

/// The result type assumed for a call nobody declared.
///
/// `VARBINARY` is opaque here ([`is_builtin`] is false for it), so [`common_type`] lets it win a
/// coercion and [`make_arith`] emits an *uninterpreted* `+` over an uninterpreted sort. `INTEGER`
/// — what this used to be — instead hands the prover genuine integer arithmetic and a total order.
///
/// The opaque choice is the faithful one whichever type the function really returns. If it really
/// returns an integer, the uninterpreted reading is an abstraction of the integer one: every real
/// behaviour is still among the modelled interpretations. If it returns a timestamp or text — which
/// is what these calls mostly are, `TIMESTAMP_TRUNC` and friends — the integer reading asserts laws
/// that do not hold of the real function, and the prover is reasoning about a program that does not
/// exist. `INTEGER` is only faithful in the first case; `VARBINARY` is faithful in both.
///
/// This was measured rather than assumed. Over a corpus of lowered cases, switching the default from
/// one to the other moved **zero verdicts** — the same pairs proved, case by case and not merely in
/// total. The weaker assumption is free here, so it is taken.
///
/// It is not faithful by itself for `=`, which both provers read as identity on VARBINARY: the
/// function may return a `numeric` or a float, two of whose values `=` calls equal and a cast to text
/// tells apart (`round(i, 1)` and `round(i, 2)`, `-sqrt(0)` and `sqrt(0)`). So the frontend reads
/// plain VARBINARY as a value whose `=` is not known to be identity ([`coarse_class`]), and
/// [`crate::equality`] refuses an operation that could tell two equal ones apart.
const UNDECLARED_RET: &str = "VARBINARY";

/// The two names a call answers to: its qualified spelling and its bare final component.
///
/// The distinction is load-bearing, because the name does two unrelated jobs.
///
/// As the **IR operator** it is the *identity* of an uninterpreted symbol, and must stay qualified:
/// collapsing `sales.total` and `hr.total` into one `TOTAL` would let the prover assume two
/// different functions are the same function, which is a false-proof channel.
///
/// As a **declaration key** it names a function, not a call site. `declare scalar function f(...)`
/// describes `f` however it is spelled at the call, so the lookup has to reach it from a qualified
/// call too. The preprocessor makes this concrete: sqlglot parses `pg_catalog.like_escape(a, b)`
/// into an `Anonymous` whose `.name` is the bare `like_escape` — which is what it writes into the
/// `declare` line — but renders the call back *qualified*. Keying only on the qualified spelling
/// throws that declaration away.
fn fn_names(f: &Function) -> (String, String) {
    let full = obj_name(&f.name).to_uppercase();
    (full.clone(), bare_name(&full).to_string())
}

/// The final component of a possibly-qualified name: `PG_CATALOG.LIKE_ESCAPE` -> `LIKE_ESCAPE`.
fn bare_name(full: &str) -> &str {
    full.rsplit('.').next().unwrap_or(full)
}

/// The type an [`OPAQUE_AGGS`] entry returns, if `name` is one.
fn opaque_agg_ret(name: &str) -> Option<&'static str> {
    OPAQUE_AGGS.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

/// Whether `name` is an aggregate this frontend knows about without being told: prover-native
/// ([`BUILTIN_AGGS`]) or uninterpreted ([`OPAQUE_AGGS`]).
fn is_known_agg(name: &str) -> bool {
    BUILTIN_AGGS.contains(&name) || opaque_agg_ret(name).is_some()
}

/// The declaration for a call: exact qualified name first, then the bare component.
///
/// Order matters. An exact match is a statement about *this* function and always wins; the bare
/// fallback is a weaker inference, used only when nothing was declared under the qualified name.
fn fn_decl<'a>(fns: &'a Fns, full: &str, bare: &str) -> Option<&'a FnDecl> {
    fns.get(full).or_else(|| fns.get(bare))
}

/// The declared return type of a function, or the default when it wasn't declared.
fn fn_ret(fns: &Fns, full: &str, bare: &str) -> String {
    fn_decl(fns, full, bare).map(|d| d.ret.clone()).unwrap_or_else(|| UNDECLARED_RET.to_string())
}

/// SOUNDNESS GUARD: a qualified call whose bare name is one of the aggregates we know about cannot
/// be classified, so it is refused rather than guessed at.
///
/// Neither reading is safe. Treating `pg_catalog.sum(x)` as the builtin asserts real summation
/// semantics for a symbol that, under some other schema, may be an unrelated user function.
/// Treating it as an ordinary scalar is worse: an aggregate on the scalar path becomes a per-row
/// function and turns one output row into one row per input row. Refusing costs completeness on a
/// spelling nobody writes by accident.
fn reject_qualified_builtin_agg(full: &str, bare: &str) -> Result<()> {
    if full != bare && is_known_agg(bare) {
        return Err(unsupported(format!("qualified builtin aggregate {full} (cannot classify)")));
    }
    Ok(())
}

/// Whether a call of `name`, a function's unqualified name in any case, is one PostgreSQL may not
/// evaluate alike each time: a function on [`VOLATILE_FUNCTIONS`], or one the DDL of the pair this
/// thread is reading creates and does not show to be a function of its arguments (a volatile one,
/// one that returns a set, an aggregate; see [`crate::beside_ddl`]).
pub fn is_volatile(name: &str) -> bool {
    VOLATILE_FUNCTIONS.iter().any(|v| v.eq_ignore_ascii_case(name)) || declared_unread(name).is_some()
}

thread_local! {
    /// The functions the DDL of the pair this thread is reading creates or alters, each with what
    /// the DDL does to it, that no call of is read as a function of its arguments
    /// (`catalog::UnreadFunction`). Empty outside a [`FunctionScope`].
    static UNREAD_FUNCTIONS: std::cell::RefCell<Vec<(String, &'static str)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// What [`crate::beside_ddl`] returns: when it is dropped, the functions the DDL creates are
/// names like any other again. Inside the crate, what `function_scope` returns, which ends what
/// `declare_unread` named since.
pub struct FunctionScope(usize);

impl Drop for FunctionScope {
    fn drop(&mut self) {
        UNREAD_FUNCTIONS.with(|f| f.borrow_mut().truncate(self.0));
    }
}

/// Until the value returned is dropped, the functions [`declare_unread`] names stay named: a pair
/// is read beside the functions its own DDL creates, and the next pair beside its own. Scopes
/// nest, an inner one adding to what the outer one holds.
#[must_use = "the functions the DDL creates are names like any other again when this is dropped"]
pub fn function_scope() -> FunctionScope {
    FunctionScope(UNREAD_FUNCTIONS.with(|f| f.borrow().len()))
}

/// Name, for the [`function_scope`] this thread is in, the functions a DDL creates that no call of
/// is read as a function of its arguments (`catalog::Catalog::unread_functions`).
pub fn declare_unread(functions: &[crate::catalog::UnreadFunction]) {
    UNREAD_FUNCTIONS.with(|f| f.borrow_mut().extend(functions.iter().map(|u| (u.name.clone(), u.why))));
}

/// What the DDL of the pair this thread is reading does to the function `name`, an unqualified
/// name in any case, if it is one [`declare_unread`] named: `creates as a volatile function`,
/// say. Matched as [`is_volatile`] matches, without the schema and without the case, which can
/// only refuse more: `public.f` and `"F"` are `f` to it.
pub fn declared_unread(name: &str) -> Option<&'static str> {
    UNREAD_FUNCTIONS.with(|f| f.borrow().iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, why)| *why))
}

/// Whether `name`, a function's unqualified name in any case, is on [`SET_RETURNING_FUNCTIONS`].
pub fn is_set_returning(name: &str) -> bool {
    SET_RETURNING_FUNCTIONS.iter().any(|v| v.eq_ignore_ascii_case(name))
}

/// Names the provers read as operators of their own, which a call must not lower to. See
/// [`refuse_reserved_call_names`].
const RESERVED_CALL_NAMES: &[&str] = &[
    // Connectives, tests and syntax forms, none of them a Postgres function. The quantifiers are
    // [`QUANTIFIER_CALL_NAMES`], refused later.
    "AND", "OR", "NOT", "CASE", "CAST", "QCAST", "IN", "EXISTS", "IS", "NULL", "TRUE", "FALSE",
    // The word forms of comparison and arithmetic. Postgres has a `div`, which truncates; the
    // provers read `DIV` as `/`.
    "EQ", "NE", "NEQ", "LT", "LE", "GT", "GE", "PLUS", "MINUS", "MULT", "DIV", "UPPERCASE",
];

/// The quantifiers, which the provers also read as their own. sqlparser builds the pattern of
/// `s LIKE ALL($1)` as a call of `ALL`, which the `LIKE` lowering refuses by name, so these are
/// refused where a call is lowered (after it) rather than by [`refuse_reserved_call_names`].
const QUANTIFIER_CALL_NAMES: &[&str] = &["ANY", "ALL", "SOME"];

/// SOUNDNESS GUARD (#163): see [`QUANTIFIER_CALL_NAMES`].
fn reject_quantifier_call(full: &str, bare: &str) -> Result<()> {
    if QUANTIFIER_CALL_NAMES.contains(&bare) {
        return Err(unsupported(format!("a call of a function named {full}, which the IR reads as its own operator")));
    }
    Ok(())
}

/// The names the lowering gives the three `TRIM`s, which the parser reads as a node of its own.
/// Postgres has no function of these names, so a call of one is a function the schema defines, and
/// lowered by its name it would be the `TRIM` (#328).
///
/// `SUBSTRING` is not here: `"substring"(s, 1, 2)` is how `pg_get_viewdef` writes the function
/// `SUBSTRING(s FROM 1 FOR 2)` calls, and a schema's views are full of it. It lowers as a call, of
/// that name, and the provers read the name as the positional function over integer positions
/// only, so `"substring"(s, 'x')`, the pattern form, is a function they know nothing of (#321).
const FORM_CALL_NAMES: &[&str] = &["TRIM_BOTH", "TRIM_LEADING", "TRIM_TRAILING"];

/// The forms Postgres's grammar reads by keyword and the provers by name. Unquoted, a call of one
/// is the form, and is lowered as it. In quotes it is a function of that name: one the schema
/// defines, with whatever meaning it gives it, or an error (#328).
const KEYWORD_FORM_NAMES: &[&str] = &["COALESCE", "NULLIF", "GREATEST", "LEAST"];

/// Whether a call with the upper-cased bare name `bare`, written in quotes or not, would lower to
/// an operator the provers interpret or the frontend writes: a name with punctuation or a space in
/// it (`<`, `||`, `IS NULL`), one of [`RESERVED_CALL_NAMES`] or [`FORM_CALL_NAMES`], one of
/// [`KEYWORD_FORM_NAMES`] in quotes, or one of the frontend's own symbols: `QP<n>` (parameter
/// `$n`), `QCAST<n>` (a cast `casts.rs` keeps) and the `Q_` family that `casts.rs` and
/// `normalize.rs` write.
fn is_reserved_call_name(bare: &str, quoted: bool) -> bool {
    let numbered =
        |prefix: &str| bare.strip_prefix(prefix).is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
    bare.bytes().any(|b| b.is_ascii() && !(b.is_ascii_alphanumeric() || b == b'_' || b == b'$'))
        || RESERVED_CALL_NAMES.contains(&bare)
        || FORM_CALL_NAMES.contains(&bare)
        || (quoted && KEYWORD_FORM_NAMES.contains(&bare))
        || bare.starts_with("Q_")
        || numbered("QP")
        || numbered("QCAST")
}

/// SOUNDNESS GUARD (#163): a call is lowered as an operator named after it, `{"operator": NAME}`,
/// and some names already mean something to the provers. `"<"("a", 1)` calls a function the DDL may
/// declare, but lowered by its name it is the comparison `a < 1`; `qp1()` would be parameter `$1`.
/// Run on the parsed input before any rewrite, since the rewrites write `Q_` and `QP` calls of
/// their own. Postgres's operators and syntax never parse as calls, so refusing these names costs
/// nothing a query could otherwise mean. A name in quotes is never Postgres's keyword form, so
/// `"coalesce"(a, b)` is refused where `coalesce(a, b)` is the form it has always been.
pub(crate) fn refuse_reserved_call_names(statements: &[sqlparser::ast::Statement]) -> Result<()> {
    for st in statements {
        let found = visit_expressions(st, |e| match e {
            Expr::Function(f) => {
                let (full, bare) = fn_names(f);
                let quoted = f.name.0.last().and_then(|p| p.as_ident()).is_some_and(|id| id.quote_style.is_some());
                if is_reserved_call_name(&bare, quoted) { ControlFlow::Break(full) } else { ControlFlow::Continue(()) }
            }
            _ => ControlFlow::Continue(()),
        });
        if let ControlFlow::Break(full) = found {
            return Err(unsupported(format!("a call of a function named {full}, which the IR reads as its own operator")));
        }
    }
    Ok(())
}

/// The prefix of every identifier the frontend's own rewrites write: the aliases `__sqleq_alias_N` of
/// [`crate::normalize::canonical_aliases`], the `__sqleq_window` of
/// [`crate::normalize::lower_rank_windows`], and the placeholders and the [`NULL_OF`] marker of
/// [`expand_grouping_sets`]. No identifier of the input may begin with it
/// ([`refuse_reserved_identifiers`]).
pub(crate) const RESERVED_PREFIX: &str = "__sqleq_";

/// SOUNDNESS GUARD: an identifier of the input that a rewrite's own symbol could be taken for. A
/// table the input aliases `__sqleq_window` would be the `RANK()` rewrite's own alias, compared with
/// itself and never before itself, so every rank 1; one aliased `__sqleq_alias_0` would be
/// indistinguishable from the alias [`crate::normalize::canonical_aliases`] gives another table. Read off the tokens of each
/// statement's text, so that every position an identifier can take is covered -- alias, column,
/// table, function, binding, qualifier, quoted or not, in any case. No name a query could otherwise
/// mean begins with the prefix.
pub(crate) fn refuse_reserved_identifiers(statements: &[sqlparser::ast::Statement]) -> Result<()> {
    for st in statements {
        let sql = st.to_string();
        if let Some(name) = reserved_identifier(&sql)? {
            return Err(unsupported(format!(
                "an identifier named {name}, which the frontend reserves for its own rewrites"
            )));
        }
        if let Some(why) = long_identifier(&sql) {
            return Err(unsupported(why));
        }
    }
    Ok(())
}

/// The SQL value keywords the parser reads as plain names (#372): unquoted, each is Postgres's
/// value of the session (the role's name, the schema a name is created in, the authenticated
/// user), whatever columns the tables have; quoted, it is a column.
pub(crate) const SESSION_VALUE_KEYWORDS: [&str; 3] = ["current_role", "current_schema", "system_user"];

/// SOUNDNESS GUARD (#372): refuse an unquoted [`SESSION_VALUE_KEYWORDS`] word in the pair's own
/// two statements, the last two of `statements`. The parser gives an identifier for it, and name
/// resolution found the column of that name, so `owner = current_role` and `owner =
/// "current_role"` were one query. A word after a `.` is a column (`t.current_role`), and one
/// before a `(` is a call (`current_schema()`), and both are read. The DDL is not asked: a
/// `DEFAULT current_role` is a value of the session, and a `CHECK` naming one is not carried
/// (`lib::immutable_check`).
pub(crate) fn refuse_session_value_keywords(statements: &[sqlparser::ast::Statement]) -> Result<()> {
    use sqlparser::tokenizer::{Token, Tokenizer};
    for st in &statements[statements.len().saturating_sub(2)..] {
        let tokens: Vec<Token> = Tokenizer::new(&sqlparser::dialect::PostgreSqlDialect {}, &st.to_string())
            .tokenize()
            .map_err(|e| unsupported(format!("a statement whose text does not tokenize: {e}")))?
            .into_iter()
            .filter(|t| !matches!(t, Token::Whitespace(_)))
            .collect();
        for (i, t) in tokens.iter().enumerate() {
            let Token::Word(w) = t else { continue };
            let keyword = w.quote_style.is_none()
                && SESSION_VALUE_KEYWORDS.iter().any(|k| w.value.eq_ignore_ascii_case(k));
            let qualified = i > 0 && tokens[i - 1] == Token::Period;
            let called = tokens.get(i + 1) == Some(&Token::LParen);
            if keyword && !qualified && !called {
                return Err(unsupported(format!(
                    "an unquoted {}, which Postgres reads as the session's value and the frontend's parser as a name",
                    w.value.to_ascii_lowercase()
                )));
            }
        }
    }
    Ok(())
}

/// The longest identifier Postgres keeps, in bytes (`NAMEDATALEN - 1`).
pub(crate) const MAX_IDENTIFIER_BYTES: usize = 63;

/// SOUNDNESS GUARD (#370): why `sql` is not read, if it has an identifier of more than
/// [`MAX_IDENTIFIER_BYTES`] bytes, quoted or not. Postgres cuts such a name to its first 63
/// bytes, so two names that differ only after them are one name to it, and two to the reader,
/// which compares whole names: a `DROP TABLE` by another long name dropped Postgres's table and
/// none of the reader's. Read off the tokens, as [`reserved_identifier`] is, so every position a
/// name can take is covered and a string literal or a comment is not. `None` for text that does
/// not tokenize, which is refused, or read as rejected DDL, elsewhere.
pub(crate) fn long_identifier(sql: &str) -> Option<String> {
    use sqlparser::tokenizer::{Token, Tokenizer};
    // MySQL cuts no name: it compares a name whole, as the reader does, and rejects one past 64
    // characters, which `crate::mysql` refuses (its names are ASCII, a byte a character).
    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: true }) {
        return None;
    }
    let tokens = Tokenizer::new(&sqlparser::dialect::PostgreSqlDialect {}, sql).tokenize().ok()?;
    tokens.into_iter().find_map(|t| match t {
        Token::Word(w) if w.value.len() > MAX_IDENTIFIER_BYTES => {
            let start: String = w.value.chars().take(20).collect();
            Some(format!(
                "an identifier of {} bytes ({start}…), which Postgres cuts to its first {MAX_IDENTIFIER_BYTES}",
                w.value.len()
            ))
        }
        _ => None,
    })
}

/// The first identifier of `sql` that begins with [`RESERVED_PREFIX`], case aside, or `None`.
pub(crate) fn reserved_identifier(sql: &str) -> Result<Option<String>> {
    use sqlparser::tokenizer::{Token, Tokenizer};
    let tokens = Tokenizer::new(&sqlparser::dialect::PostgreSqlDialect {}, sql)
        .tokenize()
        .map_err(|e| unsupported(format!("a statement whose text does not tokenize: {e}")))?;
    Ok(tokens.into_iter().find_map(|t| match t {
        Token::Word(w) if w.value.to_ascii_lowercase().starts_with(RESERVED_PREFIX) => Some(w.value),
        _ => None,
    }))
}

/// The refusal of a call of `name`, a function the DDL creates or alters ([`declared_unread`]),
/// `why` being what the DDL does to it.
pub(crate) fn unread_call(name: &str, why: &str) -> crate::error::FrontendError {
    unsupported(format!(
        "a call of {name}, which the DDL {why}: a function the DDL creates is read as a function of its \
         arguments only where it is created IMMUTABLE or STABLE and returns one value"
    ))
}

/// SOUNDNESS GUARD (#591): refuse a pair one of whose statements calls a function the DDL creates
/// or alters that is not read as a function of its arguments ([`declared_unread`]), anywhere in
/// it, in an expression or as a table function.
///
/// The lowering refuses such a call where it lowers one ([`reject_nondeterministic`]), and not
/// every part of a statement is lowered: a `RETURNING` list the two statements spell alike is
/// read as a function of the rows returned, and the list itself dropped. A volatile function there
/// sees the rows its statement has written so far, so what it returns of a row depends on the
/// order the rows are written in, which no goal compares. Asked of the statements that read or
/// write rows, the pair's two: a `CREATE VIEW` of the DDL that calls one is refused where a
/// query reads the view.
pub(crate) fn refuse_unread_calls(statements: &[sqlparser::ast::Statement]) -> Result<()> {
    use sqlparser::ast::Statement;
    for st in statements {
        if !matches!(
            st,
            Statement::Query(_)
                | Statement::Insert(_)
                | Statement::Update { .. }
                | Statement::Delete(_)
                | Statement::Merge { .. }
        ) {
            continue;
        }
        let unread = std::cell::RefCell::new(None);
        crate::calls(st, &|name: &str| {
            let why = declared_unread(name);
            if let Some(why) = why {
                unread.borrow_mut().get_or_insert((name.to_string(), why));
            }
            why.is_some()
        });
        if let Some((name, why)) = unread.into_inner() {
            return Err(unread_call(&name, why));
        }
    }
    Ok(())
}

/// SOUNDNESS GUARD: see [`VOLATILE_FUNCTIONS`]. Matched on the *bare* name, because
/// `pg_catalog.random` is still `random` and widening a refusal can only ever cost completeness.
///
/// And a function the pair's own DDL creates without showing it to be a function of its arguments
/// ([`declared_unread`]): a volatile one, one that returns a set, an aggregate. Every other
/// function nothing here knows is read as a function of its arguments, so one that is not has to
/// be refused where its declaration says so (#591).
fn reject_nondeterministic(full: &str, bare: &str) -> Result<()> {
    if let Some(why) = declared_unread(bare) {
        return Err(unread_call(full, why));
    }
    if is_volatile(bare) {
        return Err(unsupported(format!("non-deterministic function {full}")));
    }
    Ok(())
}

/// SOUNDNESS GUARD: see [`ORDER_SENSITIVE_AGGS`]. Bare-name matched for the same reason as
/// [`reject_nondeterministic`].
///
/// This fires wherever a call is lowered, not only in aggregate position, because the two positions
/// are wrong in different ways and neither is worth keeping: in aggregate position the bag would
/// determine the result, which is the unsound assumption, and in scalar position — where these
/// currently land, having matched no aggregate list — the cardinality is wrong outright.
fn reject_order_sensitive_agg(full: &str, bare: &str) -> Result<()> {
    if ORDER_SENSITIVE_AGGS.contains(&bare) {
        return Err(unsupported(format!("order-sensitive aggregate {full}")));
    }
    Ok(())
}

/// SOUNDNESS GUARD: see [`UNMODELLED_AGGS`]. Bare-name matched and called wherever a call is lowered,
/// as [`reject_order_sensitive_agg`] is.
fn reject_unmodelled_agg(full: &str, bare: &str) -> Result<()> {
    if UNMODELLED_AGGS.contains(&bare) {
        return Err(unsupported(format!("unmodelled aggregate {full}")));
    }
    Ok(())
}

/// SOUNDNESS GUARD (#320): see [`TYPE_READERS`]. Bare-name matched, as
/// [`reject_nondeterministic`] is: `pg_catalog.to_hex` is still `to_hex`.
fn reject_type_reader(full: &str, bare: &str) -> Result<()> {
    if TYPE_READERS.contains(&bare) {
        return Err(unsupported(format!(
            "{full} reads the type of its argument, which the IR does not keep: an integer and a \
             bigint are one type to it, and Postgres gives the function a result for each"
        )));
    }
    Ok(())
}

/// Every refusal the name of a scalar call decides, for the two places one is lowered: over the
/// columns of a row ([`lower_expr`]) and over the keys and aggregates of a group
/// ([`AggCtx::lower_post`]). One list, so a guard added for one position holds in the other.
///
/// The last is a SOUNDNESS GUARD of its own: see [`SET_RETURNING_FUNCTIONS`]. Such a function is not a
/// scalar, over columns or over aggregates, and lowering it as one would understate the row count.
/// It is matched on the *bare* name: `public.unnest(x)` is still `unnest`, and widening a refusal
/// can only ever cost completeness.
fn reject_call_by_name(full: &str, bare: &str) -> Result<()> {
    reject_quantifier_call(full, bare)?;
    reject_qualified_builtin_agg(full, bare)?;
    reject_nondeterministic(full, bare)?;
    reject_order_sensitive_agg(full, bare)?;
    reject_unmodelled_agg(full, bare)?;
    reject_type_reader(full, bare)?;
    if is_set_returning(bare) {
        return Err(unsupported(format!("set-returning function {full} in scalar position")));
    }
    reject_row_call(full, bare)?;
    Ok(())
}

/// SOUNDNESS GUARD (#323): a call named `ROW` that is still a call. `normalize` reads `ROW(a, b)`
/// as the tuple it is, where the keyword is unquoted and the row has two plain fields or more.
/// What is left is `ROW(a)`, `ROW()` and `ROW(t.*)`, rows the tree has no node for, and a quoted
/// `"row"(..)`, a function of the schema's. Lowered by its name each would be a scalar, whose null
/// tests are not a row's.
fn reject_row_call(full: &str, bare: &str) -> Result<()> {
    if bare == "ROW" {
        return Err(unsupported(format!(
            "a call of {full} the frontend does not read as a row of two fields or more: a row is \
             not a scalar, and its IS NULL and IS NOT NULL read each of its fields"
        )));
    }
    Ok(())
}

/// SOUNDNESS GUARD: see [`FLOAT_SUMMING_AGGS`] and [`FLOAT_ONLY_AGGS`]. `args` are the lowered
/// arguments, whose types say whether one is a float -- a float column, or a value computed from one,
/// such as `coalesce(f, 0)` or `f * 2` ([`COARSE_OPAQUE`]).
fn reject_float_summing(name: &str, args: &[Value]) -> Result<()> {
    let float = args.iter().any(|v| coarse_class(&ty_of(v)) == Some("float"));
    if FLOAT_ONLY_AGGS.contains(&name) || (float && FLOAT_SUMMING_AGGS.contains(&name)) {
        return Err(unsupported(format!(
            "{name} adds in floating point, so its result depends on the order the rows arrive in"
        )));
    }
    Ok(())
}

/// SOUNDNESS GUARD (#322): the first call of a [`SET_RETURNING_FUNCTIONS`] name in an expression
/// of `q`, by its qualified name, or `None`.
///
/// [`reject_call_by_name`] refuses such a call where it is lowered, and not every expression is.
/// A query's `ORDER BY` is dropped where nothing takes a slice of its rows, before the lowering
/// and by it, so `ORDER BY unnest(a)` was no `ORDER BY`, though it returns a row for each element
/// ([`order_by_changes_rows`] says so for the side that compares two queries unlowered). The trees
/// are asked for every expression all the same, whatever the lowering reads of them today, once
/// `normalize::unnest_in_to_any` has rewritten the shapes the frontend reads.
///
/// A call in `FROM` is not an expression, and is not found: the lowering reads every `FROM` item,
/// and refuses the ones it has no relation for.
pub(crate) fn set_returning_call(q: &Query) -> Option<String> {
    let found = visit_expressions(q, |e| match e {
        Expr::Function(f) => {
            let (full, bare) = fn_names(f);
            if is_set_returning(&bare) { ControlFlow::Break(full) } else { ControlFlow::Continue(()) }
        }
        _ => ControlFlow::Continue(()),
    });
    match found {
        ControlFlow::Break(name) => Some(name),
        ControlFlow::Continue(()) => None,
    }
}

/// The first call of a [`SET_RETURNING_FUNCTIONS`] name in `e` that no query within `e` holds, by
/// its qualified name, or `None`. For an expression of a statement's own lists (`dml::listed`),
/// where Postgres accepts no such call: one in a subquery of the expression is that query's.
pub(crate) fn set_returning_call_of(e: &Expr) -> Option<String> {
    use sqlparser::ast::{Visit, Visitor};
    /// How many queries hold the expression the walk is in.
    struct Own(usize);
    impl Visitor for Own {
        type Break = String;
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<String> {
            self.0 += 1;
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<String> {
            self.0 = self.0.saturating_sub(1);
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<String> {
            match e {
                Expr::Function(f) if self.0 == 0 => {
                    let (full, bare) = fn_names(f);
                    if is_set_returning(&bare) { ControlFlow::Break(full) } else { ControlFlow::Continue(()) }
                }
                _ => ControlFlow::Continue(()),
            }
        }
    }
    match e.visit(&mut Own(0)) {
        ControlFlow::Break(name) => Some(name),
        ControlFlow::Continue(()) => None,
    }
}

/// SOUNDNESS GUARD (#323): the target of the first cast in `q` to a row type of the DDL's
/// (`catalog::RowTypes`), as written, or `None`.
///
/// A cast's target is typed by its name ([`crate::types::map_type`]), and a name the frontend does
/// not know is a type whose values are opaque scalars. A row type's are rows, whose null tests are
/// not a scalar's: `'(1,)'::pt IS NOT NULL` is false, and so is `'(1,)'::pt IS NULL`. The catalog
/// knows which names the DDL declares as row types, so the trees are asked against it.
pub(crate) fn row_typed_cast(cat: &Catalog, q: &Query) -> Option<String> {
    let found = visit_expressions(q, |e| match e {
        Expr::Cast { data_type, .. } if cat.row_types.names(data_type) => ControlFlow::Break(data_type.to_string()),
        _ => ControlFlow::Continue(()),
    });
    match found {
        ControlFlow::Break(target) => Some(target),
        ControlFlow::Continue(()) => None,
    }
}

/// SOUNDNESS GUARD (#322): why an `ORDER BY` of `q`, or of a query inside it, cannot be dropped,
/// where a key of it changes the rows its query returns; `None` where every `ORDER BY` only orders.
///
/// An `ORDER BY` nothing takes a slice of is dropped, by `normalize::strip_dead_order_by` and by
/// [`apply_pagination`], on the ground that it only orders the rows. Two kinds of key do more:
///
/// * a call of a set-returning function, which returns a row for each value it yields;
/// * an aggregate, in a query that has none elsewhere: it makes the query an aggregate one, so
///   `SELECT 1 FROM t ORDER BY count(*)` is one row, and `SELECT 1 FROM t` a row for each of `t`.
///   Where the select list, a `GROUP BY` or a `HAVING` aggregates already ([`is_aggregated`]), the
///   key orders the groups and no more.
///
/// A key is read at its own level: a call inside a subquery of the key belongs to that subquery,
/// which the walk visits in its own right. Any name of an aggregate counts, the ones the lowering
/// refuses included, which can only refuse more.
pub(crate) fn order_by_changes_rows(fns: &Fns, q: &Query) -> Option<String> {
    use sqlparser::ast::{OrderByKind, Visit, Visitor};

    /// The first call in an expression, outside any subquery of it, that `pick` names.
    struct Level<F> {
        depth: usize,
        pick: F,
    }
    impl<F: Fn(&sqlparser::ast::Function) -> Option<String>> Visitor for Level<F> {
        type Break = String;

        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<String> {
            self.depth += 1;
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<String> {
            self.depth -= 1;
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<String> {
            match e {
                Expr::Function(f) if self.depth == 0 => match (self.pick)(f) {
                    Some(name) => ControlFlow::Break(name),
                    None => ControlFlow::Continue(()),
                },
                _ => ControlFlow::Continue(()),
            }
        }
    }
    fn call<F: Fn(&sqlparser::ast::Function) -> Option<String>>(e: &Expr, pick: F) -> Option<String> {
        match e.visit(&mut Level { depth: 0, pick }) {
            ControlFlow::Break(name) => Some(name),
            ControlFlow::Continue(()) => None,
        }
    }

    struct Find<'a> {
        fns: &'a Fns,
    }
    impl Visitor for Find<'_> {
        type Break = String;

        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<String> {
            let Some(OrderByKind::Expressions(keys)) = q.order_by.as_ref().map(|o| &o.kind) else {
                return ControlFlow::Continue(());
            };
            let aggregated = matches!(q.body.as_ref(), SetExpr::Select(s) if is_aggregated(self.fns, s));
            for key in keys {
                let srf = call(&key.expr, |f| {
                    let (full, bare) = fn_names(f);
                    is_set_returning(&bare).then_some(full)
                });
                if let Some(name) = srf {
                    return ControlFlow::Break(format!(
                        "an ORDER BY key that calls the set-returning function {name}: it returns a row \
                         for each value, where the lowering reads an ORDER BY as ordering only"
                    ));
                }
                let agg = call(&key.expr, |f| {
                    let (full, bare) = fn_names(f);
                    let named = is_known_agg(&full)
                        || is_known_agg(&bare)
                        || ORDER_SENSITIVE_AGGS.contains(&bare.as_str())
                        || UNMODELLED_AGGS.contains(&bare.as_str())
                        || fn_decl(self.fns, &full, &bare).is_some_and(|d| d.aggregate);
                    (f.over.is_none() && named).then_some(full)
                });
                if let Some(name) = agg.filter(|_| !aggregated) {
                    return ControlFlow::Break(format!(
                        "an ORDER BY key that holds the aggregate {name} in a query with no other: it \
                         makes the query one row, where the lowering reads an ORDER BY as ordering only"
                    ));
                }
            }
            ControlFlow::Continue(())
        }
    }
    match q.visit(&mut Find { fns }) {
        ControlFlow::Break(why) => Some(why),
        ControlFlow::Continue(()) => None,
    }
}

/// Lower a top-level query to a `Relation` Value, with the type of each of its output columns.
pub fn lower_query(cat: &Catalog, fns: &Fns, q: &Query) -> Result<(Value, Vec<String>)> {
    let (rel, cols) = lower_query_ctx(cat, fns, q, &[])?;
    Ok((rel, cols.into_iter().map(|(_, ty)| ty).collect()))
}

/// [`lower_query`], and the query's final ordering `order` resolved against what it lowered to
/// ([`final_order`]): `order` is the `ORDER BY` the query ended in before the rewrites that drop
/// one ran (`crate::order::aside`), or `None` of a query that ended in none. The relation and the
/// types are [`lower_query`]'s, whatever `order` is: reading the ordering refuses nothing.
pub(crate) fn lower_query_ordered<'o>(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    order: Option<&'o crate::order::Final>,
) -> Result<(Value, Vec<String>, crate::order::Side<'o>)> {
    let (body, out_cols, sortable) = lower_query_body(cat, fns, q, &[])?;
    let side = match order {
        None => crate::order::Side::None,
        Some(order) => final_order(cat, fns, q, order, &body, &out_cols, sortable.as_ref()),
    };
    let rel = match grouped_slice_widened(fns, q) {
        Some(wide) => trimmed_slice(cat, fns, &wide, &[], out_cols.len())?.0,
        None => apply_pagination(cat, fns, q, body, &out_cols, sortable.as_ref(), &[])?,
    };
    Ok((rel, out_cols.into_iter().map(|(_, ty)| ty).collect(), side))
}

/// [`lower_query`] of `q`, a query of `width` columns, with the values of `keys` as columns after
/// its own, in that order: keys of its final ordering as [`final_order`] resolved them, each a
/// column `q` returns ([`crate::order::Key::at`]) or a value its select list can take
/// ([`crate::order::Key::add`]). For a pair whose order is [`crate::order::Order::Keys`]: a proof
/// of the two queries so lowered is a proof that they return the same rows with the same values
/// of those keys.
///
/// A value no column holds is added to the select list as one more item, under a name nothing
/// in the query has, and the query is lowered as any other is. That is the query the `ORDER BY`
/// already makes of it: PostgreSQL and MySQL compute such a key beside the select items and drop
/// it after the sort. The item is read in the scope of the `FROM` clause, as the key was
/// ([`resolve_order_key`] has it an input expression), and comes after the items there are, so
/// no position and no name of the query means anything else than it did. A column `q` returns is
/// read again above the lowered query, which leaves every one of its rows as it is.
///
/// Whatever the lowering refuses of the widened query is refused here, and the caller then
/// keeps the pair as it lowered without the keys.
pub(crate) fn lower_query_keyed(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    width: usize,
    keys: &[&crate::order::Key],
) -> Result<(Value, Vec<String>)> {
    let mut wide = q.clone();
    // A name no identifier of the query or of a key holds, whatever its case.
    let text = keys.iter().fold(q.to_string(), |text, key| format!("{text} {}", key.expr)).to_lowercase();
    let stem = (0..).map(|n| format!("sqleq_order_key_{n}_")).find(|stem| !text.contains(stem)).unwrap_or_default();
    let mut places = Vec::with_capacity(keys.len());
    let mut added = 0;
    for key in keys {
        let Some(i) = key.at else {
            let SetExpr::Select(select) = wide.body.as_mut() else {
                return Err(unsupported("an ORDER BY key that is not an output column, of a query that is no select"));
            };
            select.projection.push(SelectItem::ExprWithAlias {
                expr: key.expr.clone(),
                alias: sqlparser::ast::Ident::new(format!("{stem}{added}")),
            });
            places.push(width + added);
            added += 1;
            continue;
        };
        places.push(i);
    }
    let (rel, types) = lower_query(cat, fns, &wide)?;
    if types.len() != width + added || places.iter().any(|&i| i >= types.len()) {
        return Err(unsupported("an ORDER BY key added to the select list, which changed the query's other columns"));
    }
    // Every key was added, in order: the widened query is the answer.
    if added == keys.len() {
        return Ok((rel, types));
    }
    let columns: Vec<usize> = (0..width).chain(places).collect();
    let target: Vec<Value> = columns.iter().map(|&i| json!({ "column": i, "type": types[i] })).collect();
    let types = columns.iter().map(|&i| types[i].clone()).collect();
    Ok((json!({ "project": { "target": target, "source": rel } }), types))
}

/// Whether `e` holds a parameter anywhere in it: `$N` as written, or the constant `qpN` the
/// inference modes put in its place.
///
/// PostgreSQL gives a parameter its type where it first meets it, and reads a select list before
/// the `WHERE` clause and an `ORDER BY` after it. So a sort key moved into the select list
/// ([`lower_query_keyed`]) can type a parameter the `WHERE` clause also holds, and the query
/// would no longer be the one that was written. A key with a parameter in it stays where it is.
fn holds_parameter(e: &Expr) -> bool {
    use sqlparser::ast::{Visit, Visitor};
    struct Parameters;
    impl Visitor for Parameters {
        type Break = ();
        fn pre_visit_expr(&mut self, e: &Expr) -> std::ops::ControlFlow<()> {
            let numbered = |name: &str| {
                let digits = name.strip_prefix("qp").or_else(|| name.strip_prefix("QP"));
                digits.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            };
            match e {
                Expr::Value(v) if matches!(v.value, SqlValue::Placeholder(_)) => std::ops::ControlFlow::Break(()),
                Expr::Function(f) if f.name.0.last().and_then(|p| p.as_ident()).is_some_and(|id| numbered(&id.value)) => {
                    std::ops::ControlFlow::Break(())
                }
                _ => std::ops::ControlFlow::Continue(()),
            }
        }
    }
    e.visit(&mut Parameters).is_break()
}

/// A top-level query's final ordering, key by key, against the body the query lowered to: `body`
/// with the output columns `out_cols`, and `sortable` the scope of its `FROM` where it is a select
/// with one.
///
/// Each key is resolved to the output column it sorts by, in this order:
///
/// 1. by PostgreSQL's rule for a key ([`resolve_order_key`]): a position, or a bare name an output
///    column has. Over the lowered output columns, so under a `SELECT *` too.
/// 2. a column of the `FROM` clause (`t.a`, or a bare name no output column has) is the output
///    column that holds the same value: both are lowered in the select's `FROM` scope, where a
///    column is one level of one relation, so two that lower alike are the same value on every row
///    ([`grouped_position`] argues it for a grouped select). In the MySQL dialect only of a plain
///    select, and only where every select item MySQL may take the key for is of the key's value
///    ([`mysql_key_items_agree`]).
/// 3. any other expression is the select item written as it, where the text places it there
///    (`normalize::order_key_positions`, which knows what MySQL makes of one).
///
/// A key none of them places is one no returned column is found to hold ([`crate::order::Key::at`]
/// is `None`). Where a column holds one value twice (`SELECT a, a`), the first position stands
/// for both, so `ORDER BY 1` and `ORDER BY 2` are one key.
///
/// Such a key is one the select list can take ([`crate::order::Key::add`], with the type of its
/// value) where the clause is a plain select's own, the outermost query's, and the key lowers in
/// the scope of its `FROM`: the value [`sort_sandwich`] widens a slice's projection with, which
/// [`lower_query_keyed`] adds as an item. In the MySQL dialect only a column MySQL reads as the
/// lowering does (2. above): what MySQL makes of a name inside a longer key is not followed.
/// No key that holds a parameter ([`holds_parameter`]): as a select item it would be read
/// before the `WHERE` clause, where the engine types a parameter it has not met.
///
/// A key that orders nothing ([`DeadKeys`]) is marked as one ([`crate::order::Key::dead`]), where
/// a row slice's `Sort` leaves it out, for the same reason and under the same conditions: a plain
/// select, not in the MySQL dialect.
///
/// Nothing here refuses the query. A clause that cannot be read (`USING`, a position outside the
/// list, a name two output columns have) is [`crate::order::Side::Unread`], and a key whose value
/// does not lower is one no column holds: PostgreSQL may reject the query for it, which the
/// lowering has never checked of an `ORDER BY` nothing takes a slice of.
fn final_order<'o>(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    order: &'o crate::order::Final,
    body: &Value,
    out_cols: &OutCols,
    sortable: Option<&SortScope>,
) -> crate::order::Side<'o> {
    use crate::casts::unwrap_nested;
    use crate::order::{Key, Side};
    use sqlparser::ast::OrderByKind;

    let OrderByKind::Expressions(keys) = &order.clause.kind else { return Side::Unread };
    let mysql = crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: true });
    // What each output column holds over the `FROM` scope, where the select has one and says.
    let (scope, held, mut dead): (Option<&Scope>, Vec<Option<Value>>, Option<DeadKeys>) = match sortable {
        Some(SortScope { scope, outputs: SortOutputs::Widened }) => {
            let (targets, source) = split_projection(body, out_cols, scope.base);
            let dead = (!mysql).then(|| DeadKeys::of(cat, scope.base, &source));
            (Some(scope), targets.into_iter().map(Some).collect(), dead)
        }
        Some(SortScope { scope, outputs: SortOutputs::Distinct(outputs) }) if !mysql => {
            (Some(scope), outputs.iter().cloned().map(Some).collect(), None)
        }
        Some(SortScope { scope, outputs: SortOutputs::Grouped(items) }) if !mysql => (Some(scope), items.clone(), None),
        _ => (None, Vec::new(), None),
    };
    let held = if held.len() == out_cols.len() { held } else { Vec::new() };
    // The select the clause is of, where it is the outermost query's own.
    let select = match q.body.as_ref() {
        SetExpr::Select(s) if order.depth == 0 => Some(s.as_ref()),
        _ => None,
    };
    let mysql_takes = |scope: &Scope, e: &Expr| {
        select.is_some_and(|s| mysql_key_items_agree(cat, scope, fns, s, e).is_ok())
    };
    // The scope a key the select list can take is lowered in: a plain select's own clause's.
    let plain = match sortable {
        Some(SortScope { scope, outputs: SortOutputs::Widened }) if select.is_some() => Some(scope),
        _ => None,
    };
    // The first output column that holds `v`, and the first that holds what column `i` does.
    let holds = |v: &Value| held.iter().position(|h| h.as_ref() == Some(v));
    let first = |i: usize| held.get(i).and_then(Option::as_ref).and_then(holds).unwrap_or(i);

    let mut out = Vec::with_capacity(keys.len());
    for (key, written) in keys.iter().zip(&order.written) {
        if key.with_fill.is_some() {
            return Side::Unread;
        }
        let Ok(ord) = ord_string(&key.options) else { return Side::Unread };
        let Ok(resolved) = resolve_order_key(&key.expr, out_cols, "ORDER BY") else { return Side::Unread };
        let (at, value, add) = match resolved {
            OrderKey::Output(i) => (Some(first(i)), held.get(i).cloned().flatten(), None),
            OrderKey::Input(e) => {
                let column = matches!(unwrap_nested(e), Expr::Identifier(_) | Expr::CompoundIdentifier(_));
                let value = match scope {
                    Some(scope) if column && (!mysql || mysql_takes(scope, e)) => lower_expr(cat, scope, fns, e).ok(),
                    _ => None,
                };
                let at = value.as_ref().and_then(holds).or((*written).filter(|&i| i < out_cols.len())).map(first);
                let add = match plain {
                    Some(scope) if at.is_none() && (!mysql || value.is_some()) && !holds_parameter(e) => {
                        value.clone().or_else(|| lower_expr(cat, scope, fns, e).ok()).map(|v| ty_of(&v))
                    }
                    _ => None,
                };
                (at, value.or_else(|| at.and_then(|i| held.get(i).cloned().flatten())), add)
            }
        };
        // No key is asked once the keys before it leave no two rows tied; a key the filter holds
        // to one value orders nothing; any other orders, and counts as kept where its value is
        // known.
        let orders_nothing = dead.as_mut().is_some_and(|dead| dead.total || value.as_ref().is_some_and(|v| dead.is(v)));
        out.push(Key { at, ty: at.map(|i| out_cols[i].1.clone()), ord, expr: &key.expr, dead: orders_nothing, add });
    }
    Side::Keys(out)
}

/// Lower a query in an enclosing context (`outer` = visible enclosing bindings, empty at top level),
/// returning the relation and its output columns. The output columns are needed when the query is a
/// derived table or subquery so the enclosing query can resolve its columns.
fn lower_query_ctx(cat: &Catalog, fns: &Fns, q: &Query, outer: &[Binding]) -> Result<(Value, OutCols)> {
    if let Some(wide) = grouped_slice_widened(fns, q) {
        let width = match q.body.as_ref() {
            SetExpr::Select(s) => s.projection.len(),
            _ => return Err(unsupported("ORDER BY key is not an output column")),
        };
        return trimmed_slice(cat, fns, &wide, outer, width);
    }
    let (rel, out_cols, sortable) = lower_query_body(cat, fns, q, outer)?;
    let rel = apply_pagination(cat, fns, q, rel, &out_cols, sortable.as_ref(), outer)?;
    Ok((rel, out_cols))
}

/// In the SQLite dialect: `q` with one more select item for each key of its `ORDER BY` that no
/// item holds, where `q` is a row slice of a grouped select and the key holds an aggregate
/// (`SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC LIMIT 1`); `None` of any other
/// query.
///
/// A grouped select's key has to be a select item's value ([`grouped_position`]), since nothing
/// above its `Group` can address the rows of a group. Such a key is a value of the group all the
/// same: SQLite computes it beside the select items, sorts the groups by it and returns the
/// items. That is the query with the key as an item, sliced, and the item dropped again
/// ([`trimmed_slice`]), and a new item changes no group and no other item. The item is written
/// as the key is, so [`projected_as`] finds it for the key, and it is named as nothing in the
/// query is. A `DISTINCT` is not widened: another item there is another row. Nor is a query with
/// a key that is a position past its items, which would be a position of the wider one.
///
/// Only where a slice reads the order. Any other `ORDER BY` is no part of a plan.
fn grouped_slice_widened(fns: &Fns, q: &Query) -> Option<Query> {
    use sqlparser::ast::OrderByKind;
    if !crate::dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true }) {
        return None;
    }
    q.limit_clause.as_ref()?;
    let SetExpr::Select(s) = q.body.as_ref() else { return None };
    if !is_aggregated(fns, s) || s.distinct.is_some() || s.projection.iter().any(|it| item_expr(it).is_none()) {
        return None;
    }
    let OrderByKind::Expressions(keys) = &q.order_by.as_ref()?.kind else { return None };
    // A position counts the items written. One past them is an error, which the query as it is
    // written gets below; here it would name an item added.
    let written = i128::try_from(s.projection.len()).ok()?;
    let in_range = |key: &Expr| matches!(key_position(key, "ORDER BY"), Ok(at) if at.is_none_or(|n| n <= written));
    if !keys.iter().all(|key| in_range(&key.expr)) {
        return None;
    }
    let hidden: Vec<&Expr> =
        keys.iter().map(|key| &key.expr).filter(|e| contains_agg(fns, e) && projected_as(q, e).is_none()).collect();
    if hidden.is_empty() {
        return None;
    }
    let text = q.to_string().to_lowercase();
    let stem = (0..).map(|n| format!("sqleq_slice_key_{n}_")).find(|stem| !text.contains(stem))?;
    let mut wide = q.clone();
    let SetExpr::Select(select) = wide.body.as_mut() else { return None };
    for (n, e) in hidden.into_iter().enumerate() {
        // One item for a key written twice: the second is then the first one's.
        if select.projection.iter().any(|it| item_expr(it) == Some(e)) {
            continue;
        }
        select.projection.push(SelectItem::ExprWithAlias {
            expr: e.clone(),
            alias: sqlparser::ast::Ident::new(format!("{stem}{n}")),
        });
    }
    Some(wide)
}

/// The query `wide` lowered, and its first `width` columns alone: what
/// [`grouped_slice_widened`] made of a query of `width` columns, without the items it added.
fn trimmed_slice(cat: &Catalog, fns: &Fns, wide: &Query, outer: &[Binding], width: usize) -> Result<(Value, OutCols)> {
    let (rel, mut out_cols) = lower_query_ctx(cat, fns, wide, outer)?;
    if out_cols.len() <= width {
        return Err(unsupported("ORDER BY key is not an output column"));
    }
    out_cols.truncate(width);
    let base = Scope::outer_width(outer);
    let trim: Vec<Value> =
        out_cols.iter().enumerate().map(|(i, (_, t))| json!({ "column": base + i, "type": t })).collect();
    Ok((json!({ "project": { "target": trim, "source": rel } }), out_cols))
}

/// [`lower_query_ctx`] up to the query's body: what it lowers to before [`apply_pagination`] reads
/// its `ORDER BY` and its row slice, with the scope a key of them is lowered in.
fn lower_query_body(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    outer: &[Binding],
) -> Result<(Value, OutCols, Option<SortScope>)> {
    // `normalize::inline_ctes` replaces every binding it can with its definition and leaves the
    // `WITH` in place when one is recursive or writes. Nothing here reads a binding, so lowering past
    // it would resolve its name as whatever base table has that name, and drop its effect.
    if q.with.is_some() {
        return Err(unsupported("WITH clause that is not inlined (RECURSIVE, or a data-modifying binding)"));
    }
    // Every query node passes through here, so this is the one place a lock clause can be caught.
    // Identical ones were already dropped by `normalize::strip_identical_locks`, and the ones on
    // the same subqueries in two places by `normalize::strip_locks_on_equal_subqueries`; any left
    // differ between the sides, and the prover has no concurrency to tell them apart.
    if !q.locks.is_empty() {
        return Err(unsupported(
            "row-locking clause (FOR UPDATE / FOR SHARE) not identical on both sides",
        ));
    }
    let ord = OrderCtx::Known(q.order_by.as_ref());
    lower_setexpr_ctx(cat, fns, q.body.as_ref(), outer, ord)
}

/// Wrap a lowered body in the prover's `Sort` when the query takes a row slice.
///
/// A slice is what makes the order observable at its own level, and then the whole clause has to be
/// carried. `ORDER BY` on its own gets no node and is dropped: bag semantics make the order of a
/// query's rows immaterial to its own value.
///
/// # A dropped subquery `ORDER BY` is still observable above it
///
/// Immaterial to the query's value is not immaterial to what reads its rows. Postgres hands an
/// enclosing query a subquery's rows in the order its `ORDER BY` sorted them, and an operation above
/// that keeps the first or the last of them sees that order:
///
/// - a row slice or `DISTINCT ON` whose own ordering leaves the choice open: `SELECT id FROM
///   (SELECT id FROM t ORDER BY id) s LIMIT 1` returns the smallest `id`, and with `DESC` the
///   largest;
/// - an operation that keeps one member of a class of values `=` calls equal -- `DISTINCT`,
///   `GROUP BY`, a set operation other than `UNION ALL`, `min`, `max` -- where a later read tells
///   the members apart (`2.0` and `2.00` are one `numeric` and two strings);
/// - an aggregate that folds the rows in order: the [`ORDER_SENSITIVE_AGGS`], and the
///   [`FLOAT_SUMMING_AGGS`] over a float.
///
/// So a dropped subquery `ORDER BY` is guarded three ways. A slice or `DISTINCT ON` above it that its
/// order can decide is refused here ([`refuse_slice_over_dropped_order`],
/// [`refuse_distinct_on_over_dropped_order`]). The aggregates are refused wherever they are lowered.
/// And a pair whose queries drop one ([`drops_subquery_order`]) is not taken to be one plan, so the
/// checks that let a read telling two members apart through when both sides lower alike refuse it
/// there too (`crate::emit`). The outermost query's `ORDER BY` has nothing above it to observe it.
///
/// # What `Sort` means to the prover, and why an opaque node still proves things
///
/// `Sort` evaluates to a chain of *uninterpreted* `HOp` applications (`relation.rs:436`) — one
/// `sort` per collation entry, bottoming out in `limit(count, offset, src)` or `offset(n, src)`.
/// Three cases are interpreted rather than opaque (`partial.rs:124`): `limit(0, _)` is the empty
/// bag, and `limit(1, ·)` over a degenerate source and `offset(0, ·)` are the identity.
///
/// Opaque does not mean inert. The memo key that mints the `HOp` symbol holds the
/// *SMT-canonicalized* source relation, so two sides whose bodies are equal modulo the solver —
/// commuted `AND`s, `a > 0` against `a >= 1`, commuted joins — land on the same symbol and the
/// wrapper is transparent to them. What congruence cannot see through is a difference in the
/// pagination *itself*; those pairs simply go unproved, which is the conservative direction.
///
/// # The collation index is a tuple position, not a level
///
/// Column references elsewhere in this module are absolute de-Bruijn levels (see [`crate::scope`]).
/// The collation index is not one: it is a 0-based position in the *source relation's output tuple*,
/// which here is `out_cols`. Confirmed against the prover's own fixtures — in
/// `tests/calcite/testSortProjectTranspose1.json` a `Sort` over a two-column `Project` carries
/// `collation: [[1, "INTEGER", "ASCENDING"]]`.
///
/// # Order is not canonicalized, deliberately
///
/// Evaluation pops the collation from the *end*, so entry order fixes the nesting of `sort` HOps and
/// therefore the symbol. Sorting or deduplicating the collation to make more pairs match would make
/// `ORDER BY a, b` congruent to `ORDER BY b, a`, which is a false-proof channel. The clause order is
/// preserved verbatim.
///
/// # An inherited assumption, stated because it is the one soft spot
///
/// Treating `sort` as a function of its source makes a slice deterministic, whereas real SQL leaves
/// the choice among tied rows — and all rows under a bare `LIMIT` with no `ORDER BY` — unspecified.
/// That is the prover's abstraction and the standard one, and it is the same assumption
/// [`crate::normalize::strip_identical_pagination`] already rests on; this function inherits it
/// rather than widening it.
fn apply_pagination(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    rel: Value,
    out_cols: &OutCols,
    sortable: Option<&SortScope>,
    outer: &[Binding],
) -> Result<Value> {
    refuse_distinct_on_over_dropped_order(q)?;
    let Some((limit, offset)) = row_slice(cat, fns, q, outer)? else {
        if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }) {
            mysql_unsliced_order(cat, fns, q, out_cols, sortable)?;
        }
        return Ok(rel);
    };
    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }) {
        mysql_sliced_order_items(cat, fns, q, out_cols, sortable)?;
    }
    let collation = match collation(cat, fns, q, out_cols, sortable)? {
        CollationPlan::Direct(c) => c,
        // At least one key is an input expression, so the `Sort` has nothing to point at until it
        // is lowered in the select's FROM scope; only a select has one. See [`sort_sandwich`].
        CollationPlan::NeedsExtension => {
            return match sortable {
                Some(SortScope { scope, outputs: SortOutputs::Widened }) => {
                    sort_sandwich(cat, fns, scope, None, q, rel, out_cols, limit, offset)
                }
                Some(SortScope { scope, outputs: SortOutputs::Distinct(outputs) }) => {
                    sort_sandwich(cat, fns, scope, Some(outputs), q, rel, out_cols, limit, offset)
                }
                // A grouped select's keys were matched to its items in [`collation`] already, so
                // this one orders by a value no output column holds, and nothing above the `Group`
                // can address the FROM scope to add one.
                Some(SortScope { outputs: SortOutputs::Grouped(_), .. }) | None => {
                    // A set operation's result can be ordered only by its own output columns, so
                    // Postgres rejects this one outright.
                    if matches!(q.body.as_ref(), SetExpr::SetOperation { .. }) {
                        return Err(schema("ORDER BY key is not an output column of a set operation"));
                    }
                    Err(unsupported("ORDER BY key is not an output column"))
                }
            };
        }
    };
    // Asked of every key the clause has: one that orders nothing still says the column is keyed.
    refuse_slice_over_dropped_order(q, &collation, out_cols.len())?;
    let drops_dead_keys = crate::dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false });
    let collation = match sortable {
        Some(SortScope { scope, outputs: SortOutputs::Widened }) if drops_dead_keys => {
            let (targets, source) = split_projection(&rel, out_cols, scope.base);
            let mut dead = DeadKeys::of(cat, scope.base, &source);
            let value = |entry: &Value| entry.get(0).and_then(Value::as_u64).and_then(|i| targets.get(i as usize));
            collation.into_iter().filter(|entry| !value(entry).is_some_and(|v| dead.is(v))).collect()
        }
        _ => collation,
    };
    Ok(json!({
        "sort": { "collation": collation, "limit": limit, "offset": offset, "source": rel }
    }))
}

/// Which `ORDER BY` keys of a row slice cannot order two rows of the slice's source (#415). The
/// slice is the same slice without such a key, so it is not written into the `Sort`: two slices
/// that differ only in keys that order nothing are then one node, which every prover reads alike.
///
/// Read off the lowered source, where every name is already a column level, in clause order:
///
/// * **A key the filter holds to one value.** The source is a filter with a conjunct `column =
///   constant` (a literal or a parameter, either way round), and the key is that column. Every row
///   the slice reads passed the conjunct, so any two of them are equal in the column under the
///   type's `=`, which is the equality of the ordering `ORDER BY` sorts by: they tie on the key,
///   and the next key decides as if this one were not written. `ORDER BY tenant, ready_at` under
///   `WHERE tenant = $1` is `ORDER BY ready_at`.
/// * **Every key after the kept keys hold a key of the table.** The source is one table (under a
///   filter or not), so its rows are rows of that table, and the columns kept so far, with the
///   ones the filter holds to one value, contain a `NOT NULL` key of it
///   ([`crate::catalog::Table::not_null_keys`]). No two rows tie on those, so no later key is
///   ever asked. `ORDER BY id, ready_at` over a table keyed by `id` is `ORDER BY id`.
///
/// Anything else keeps its keys: a source that is a join, a grouping or a derived table has no key
/// read here, and a key that is an expression is neither held to a value nor part of a key. The
/// order of the kept keys is the clause's ([`apply_pagination`] says why it must be).
struct DeadKeys {
    /// The column levels the source's filter equates to a constant.
    pinned: Vec<u64>,
    /// The `NOT NULL` keys of the one table the source reads, as column levels.
    keys: Vec<Vec<u64>>,
    /// The column levels of the keys kept so far.
    kept: Vec<u64>,
    /// Whether `pinned` and `kept` contain one of `keys`: no two rows of the source tie on the
    /// keys kept so far.
    total: bool,
}

impl DeadKeys {
    /// For a slice whose source projects `source`, the relation of a select's `FROM` and `WHERE`
    /// whose first column is at level `base`.
    fn of(cat: &Catalog, base: usize, source: &Value) -> DeadKeys {
        let mut pinned = Vec::new();
        let mut table = source;
        if let Some(filter) = source.get("filter") {
            if let (Some(condition), Some(below)) = (filter.get("condition"), filter.get("source")) {
                pinned_levels(condition, &mut pinned);
                table = below;
            }
        }
        let keys = table
            .get("scan")
            .and_then(Value::as_u64)
            .and_then(|i| cat.tables.get(i as usize))
            .map(|t| t.not_null_keys().map(|k| k.iter().map(|&c| (base + c) as u64).collect()).collect())
            .unwrap_or_default();
        let mut dead = DeadKeys { pinned, keys, kept: Vec::new(), total: false };
        dead.total = dead.covered();
        dead
    }

    fn covered(&self) -> bool {
        self.keys.iter().any(|k| k.iter().all(|c| self.pinned.contains(c) || self.kept.contains(c)))
    }

    /// Whether the next key of the clause, whose value is `v`, orders nothing. A key that does is
    /// counted as kept.
    fn is(&mut self, v: &Value) -> bool {
        if self.total {
            return true;
        }
        let Some(level) = column_level(v) else { return false };
        if self.pinned.contains(&level) {
            return true;
        }
        self.kept.push(level);
        self.total = self.covered();
        false
    }
}

/// The level of `v` if it is a column and nothing more.
fn column_level(v: &Value) -> Option<u64> {
    let o = v.as_object()?;
    o.keys().all(|k| k == "column" || k == "type").then(|| o.get("column")?.as_u64()).flatten()
}

/// The columns a condition equates to a constant in a conjunct of its own, added to `out`.
fn pinned_levels(condition: &Value, out: &mut Vec<u64>) {
    let Some(args) = condition.get("operand").and_then(Value::as_array) else { return };
    match (condition.get("operator").and_then(Value::as_str), args.as_slice()) {
        (Some("AND"), _) => args.iter().for_each(|a| pinned_levels(a, out)),
        (Some("="), [a, b]) => {
            for (column, other) in [(a, b), (b, a)] {
                if let (Some(level), true) = (column_level(column), is_row_constant(other)) {
                    out.push(level);
                }
            }
        }
        _ => {}
    }
}

/// Whether a lowered value is the same for every row of a query: a literal, or a parameter. A call
/// is not taken to be, though its arguments are: a function the DDL declares may be volatile.
fn is_row_constant(v: &Value) -> bool {
    let literal = |v: &Value| v.get("operand").and_then(Value::as_array).is_some_and(|a| a.is_empty());
    let Some(args) = v.get("operand").and_then(Value::as_array) else { return false };
    let parameter = v.get("operator").and_then(Value::as_str).is_some_and(|name| {
        name.strip_prefix("QP").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    });
    literal(v) || (parameter && args.iter().all(literal))
}

/// In the MySQL dialect, refuse an `ORDER BY` of `q` that takes no slice, which the lowering drops,
/// where MySQL may reject a key of it. MySQL resolves every key, whether or not anything takes a
/// slice of the rows, and rejects the query over one it does not take; so the keys are read here as
/// far as its rules for them go, and nothing of them is kept. A key that is an output column, a
/// position or a name the select list gives ([`resolve_order_key`]), it takes; of the rest:
///
/// * of a `SELECT DISTINCT`, one written as a select item, or one every column of this query's
///   tables in which is an output column that is that column, and no other (ERROR 3065);
/// * of a set operation, or a select with no `FROM`, none (ERROR 1054, 1250), and a select item
///   written alike of the second;
/// * of a plain select, any expression over its tables, whose columns are read here, so that a
///   name no table has is refused as it is elsewhere;
/// * of a grouped select, what [`mysql_grouped_order`] reads there.
///
/// PostgreSQL takes of a `SELECT DISTINCT` only an output column, and the lowering with a slice
/// too, so with a slice nothing is read here.
fn mysql_unsliced_order(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    out_cols: &OutCols,
    sortable: Option<&SortScope>,
) -> Result<()> {
    use sqlparser::ast::OrderByKind;

    let Some(order_by) = &q.order_by else { return Ok(()) };
    let OrderByKind::Expressions(keys) = &order_by.kind else { return Err(unsupported("ORDER BY ALL")) };
    for key in keys {
        let OrderKey::Input(e) = resolve_order_key(&key.expr, out_cols, "ORDER BY")? else { continue };
        match sortable {
            Some(SortScope { outputs: SortOutputs::Grouped(_), .. }) => {}
            // Every error of the key: MySQL rejects a name two tables have (ERROR 1052) and a
            // subquery it rejects elsewhere, and a key the lowering cannot read is one it cannot
            // say MySQL takes.
            Some(SortScope { scope, outputs: SortOutputs::Widened }) => {
                lower_expr(cat, scope, fns, e).map_err(|err| match err {
                    crate::error::FrontendError::Unsupported(m) => unsupported(format!(
                        "in the MySQL dialect, an ORDER BY key, which MySQL reads with or without a LIMIT: {m}"
                    )),
                    err => err,
                })?;
            }
            Some(SortScope { scope, outputs: SortOutputs::Distinct(outputs) }) => {
                let SetExpr::Select(s) = q.body.as_ref() else {
                    return Err(unsupported("ORDER BY key of a SELECT DISTINCT that is not a select"));
                };
                if s.projection.iter().filter_map(item_expr).any(|x| mysql_order_key_is_item(x, e)) {
                    continue;
                }
                let mut read = Vec::new();
                ir_levels(&lower_expr(cat, scope, fns, e)?, &mut read);
                let output = |level: usize| {
                    outputs.iter().any(|o| o.get("column").and_then(Value::as_u64) == Some(level as u64))
                };
                if !read.into_iter().filter(|&level| own_level(scope, level)).all(output) {
                    return Err(unsupported(
                        "in the MySQL dialect, an ORDER BY key of a SELECT DISTINCT that reads a column the select \
                         list does not hold: MySQL rejects it (ERROR 3065), with or without a LIMIT",
                    ));
                }
            }
            None => {
                if projected_as(q, e).is_none() {
                    return Err(unsupported(
                        "in the MySQL dialect, an ORDER BY key that is not an output column of a set operation or a \
                         select with no FROM: MySQL rejects it, with or without a LIMIT",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// In the MySQL dialect, refuse an `ORDER BY` key of a grouped select that MySQL may reject.
///
/// MySQL reads an `ORDER BY` of a grouped select as it reads the select list, with a `LIMIT` or
/// without one: a key that is no output column (a position, a name the select list gives) and no
/// select item as written it rejects where it reads a column the `GROUP BY` keys do not determine
/// (ERROR 1055). With a slice the lowering takes only an output column or such an item
/// ([`grouped_position`]); without one it drops the `ORDER BY`. So the rest of the keys are read
/// here, over the groups as an item is ([`AggCtx::lower_whole`], from a copy of `ag`, which keeps
/// nothing of them), and one the lowering cannot read so is refused. With a slice none is left that
/// [`apply_pagination`] does not refuse.
///
/// A column of the key that `grouped`, the columns the dependence is read from
/// ([`extend_with_determined`]), determines is a key of the copy, as one an item reads is of `ag`:
/// MySQL takes `GROUP BY id ORDER BY name` of a table whose key is `id`.
///
/// Of a `SELECT DISTINCT` MySQL also holds the key to the rule [`mysql_unsliced_order`] says
/// (ERROR 3065, and 3066 of an aggregate): every column of this query in it is a select item that is
/// that column, and it holds no aggregate.
fn mysql_grouped_order(
    ag: &AggCtx,
    s: &Select,
    order: &OrderBy,
    out_cols: &OutCols,
    grouped: &[usize],
) -> Result<()> {
    use sqlparser::ast::OrderByKind;

    let OrderByKind::Expressions(keys) = &order.kind else { return Err(unsupported("ORDER BY ALL")) };
    for key in keys {
        let OrderKey::Input(e) = resolve_order_key(&key.expr, out_cols, "ORDER BY")? else { continue };
        if s.projection.iter().filter_map(item_expr).any(|x| mysql_order_key_is_item(x, e)) {
            continue;
        }
        if matches!(s.distinct, Some(Distinct::Distinct)) {
            let held: Vec<usize> = s
                .projection
                .iter()
                .filter_map(item_expr)
                .filter_map(column_name)
                .filter_map(|(q, n)| ag.scope.try_resolve(q.as_deref(), &n).ok().flatten().map(|(level, _)| level))
                .collect();
            let mut read = Vec::new();
            if !contains_agg(ag.fns, e) {
                if let Ok(v) = lower_expr(ag.cat, ag.scope, ag.fns, e) {
                    ir_levels(&v, &mut read);
                    read.retain(|&level| own_level(ag.scope, level));
                    if read.iter().all(|level| held.contains(level)) {
                        continue;
                    }
                }
            }
            return Err(unsupported(
                "in the MySQL dialect, an ORDER BY key of a SELECT DISTINCT that reads a column the select list does \
                 not hold, or an aggregate: MySQL rejects it (ERROR 3065, 3066), with or without a LIMIT",
            ));
        }
        // `HAVING` reads an alias, and an `ORDER BY` key none but whole (the reader's rule).
        let mut probe = AggCtx { aliases: HashMap::new(), ..ag.clone() };
        let mut cands = Vec::new();
        post_columns(ag.cat, ag.scope, ag.fns, e, &mut cands);
        for v in cands {
            if !probe.key_vals.contains(&v) && constant_per_group(ag.cat, ag.scope, grouped, &v) {
                probe.key_vals.push(v);
                probe.key_spelled.push(None);
            }
        }
        probe.lower_whole(e).map_err(|err| match err {
            crate::error::FrontendError::Unsupported(m) => unsupported(format!(
                "in the MySQL dialect, an ORDER BY key of a grouped select, which MySQL reads with or without a \
                 LIMIT: {m}"
            )),
            err => err,
        })?;
    }
    Ok(())
}

/// SOUNDNESS GUARD: refuse a row slice of `q` that the order of its input rows can decide, where a
/// query inside `q` sets that order with an `ORDER BY` the lowering drops (see [`apply_pagination`]).
///
/// `collation` is the slice's ordering, as [`collation`] or [`sort_sandwich`] built it, and `n_out`
/// the number of columns `q` returns. The input order cannot decide the slice when the ordering keys
/// every one of those columns: rows it ties are then equal under `=` in every column the slice
/// returns, so whichever of them it keeps, the bag of values is the same. Which members of their
/// classes it keeps can still differ, and a read above that tells them apart is refused because the
/// pair is not then taken to be one plan. Any other ordering, or none, leaves the choice to the input
/// order. Which query inside `q` drops its `ORDER BY` is not asked, so one whose rows never reach the
/// slice (a sibling below a slice of its own, say) refuses too.
fn refuse_slice_over_dropped_order(q: &Query, collation: &[Value], n_out: usize) -> Result<()> {
    let keyed = |i: usize| collation.iter().any(|e| e.get(0).and_then(Value::as_u64) == Some(i as u64));
    if (0..n_out).all(keyed) || !drops_subquery_order(q) {
        return Ok(());
    }
    Err(unsupported(
        "row slice over a subquery ORDER BY the lowering drops: the order it gives the rows can decide which \
         rows the slice keeps",
    ))
}

/// SOUNDNESS GUARD: refuse a `DISTINCT ON` of `q` over a query inside `q` whose `ORDER BY` the
/// lowering drops (see [`apply_pagination`]). The order the rows arrive in decides which row of each
/// key `DISTINCT ON` keeps wherever its own `ORDER BY` leaves a tie, and that is taken to be always,
/// which refuses more than it has to and asks nothing of the ordering.
fn refuse_distinct_on_over_dropped_order(q: &Query) -> Result<()> {
    let distinct_on = matches!(q.body.as_ref(), SetExpr::Select(s) if matches!(s.distinct, Some(Distinct::On(_))));
    if distinct_on && drops_subquery_order(q) {
        return Err(unsupported(
            "DISTINCT ON over a subquery ORDER BY the lowering drops: the order it gives the rows can decide \
             which row of each key DISTINCT ON keeps",
        ));
    }
    Ok(())
}

/// Calcite's `Project(trim) <- Sort <- Project(outputs ++ keys)`, for an `ORDER BY` over a value the
/// query does not output — `SELECT a FROM t ORDER BY b LIMIT 1`, or `ORDER BY lower(n)`.
///
/// The `Sort` collation is a position in its *source's* output tuple, so the only way to order by
/// something the projection dropped is to stop dropping it: lower the key in the select's own scope,
/// append it to the projection, point the collation at the new position, and trim it back off above
/// the `Sort` so the query's output is unchanged.
///
/// # Why this needs the select's scope, and why only a plain select is widened
///
/// The key is an arbitrary expression over the FROM bindings, which only [`lower_select_ctx`] has.
/// It passes its [`Scope`] up for exactly this ([`SortScope`]). Only a result that is a projection
/// directly over the FROM relation can be widened. A `DISTINCT` or a `DISTINCT ON` puts a `Group`
/// in between, and a FROM-scope expression cannot be addressed through one — appending it there
/// would silently order by whatever column happens to sit at that index — so there the key must
/// already be the value of an output column (`outputs`, `Some` for exactly this), which is
/// Postgres's own rule for `SELECT DISTINCT` (its `ORDER BY` expressions must appear in the select
/// list), and is refused otherwise. A `GROUP BY` puts a `Group` in between too, and its key must be
/// a select item's value in the same way; that is matched in [`collation`] ([`grouped_position`]),
/// and a grouped select never comes here. Set operations and `VALUES` get no scope at all, having
/// no single FROM scope to resolve against; those keep the refusal.
///
/// Keys are resolved by [`resolve_order_key`], so an output name or position here means what it
/// means in [`collation`], and ambiguity is still refused rather than resolved.
#[allow(clippy::too_many_arguments)]
fn sort_sandwich(
    cat: &Catalog,
    fns: &Fns,
    scope: &Scope,
    outputs: Option<&[Value]>,
    q: &Query,
    rel: Value,
    out_cols: &OutCols,
    limit: Option<Value>,
    offset: Option<Value>,
) -> Result<Value> {
    use sqlparser::ast::OrderByKind;

    let Some(order_by) = &q.order_by else {
        // `CollationPlan::NeedsExtension` is only reachable with keys to resolve.
        return Err(unsupported("ORDER BY key is not an output column"));
    };
    let OrderByKind::Expressions(keys) = &order_by.kind else {
        return Err(unsupported("ORDER BY ALL"));
    };

    let base = scope.base;
    let (mut targets, source) = match outputs {
        Some(outputs) => (outputs.to_vec(), Value::Null),
        None => split_projection(&rel, out_cols, base),
    };
    let mut collation = Vec::with_capacity(keys.len());
    // Only a plain select's source is the relation of its FROM and WHERE.
    let mut dead = (outputs.is_none() && crate::dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false }))
        .then(|| DeadKeys::of(cat, base, &source));
    let mut unwritten = Vec::new();
    for key in keys {
        if key.with_fill.is_some() {
            return Err(unsupported("ORDER BY ... WITH FILL"));
        }
        let v = order_key_value(cat, scope, fns, &key.expr, &targets, out_cols, "ORDER BY")?;
        if outputs.is_some() && crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }) {
            mysql_distinct_order_key(q, &key.expr, out_cols, &targets, &v)?;
        }
        if outputs.is_some() && !targets.contains(&v) {
            // Under a plain `DISTINCT` Postgres rejects a key outside the select list; under
            // `DISTINCT ON` it accepts one.
            if matches!(q.body.as_ref(), SetExpr::Select(s) if matches!(s.distinct, Some(Distinct::Distinct))) {
                return Err(schema("ORDER BY key is not an output column of a SELECT DISTINCT"));
            }
            return Err(unsupported("ORDER BY key is not an output column"));
        }
        let ty = ty_of(&v);
        let ord = ord_string(&key.options)?;
        // A key that orders nothing is not written ([`DeadKeys`]), and adds no column. One on an
        // output column still says that column is keyed, to the guard below.
        if dead.as_mut().is_some_and(|dead| dead.is(&v)) {
            if let Some(idx) = targets.iter().position(|t| *t == v) {
                unwritten.push(json!([idx, ty, ord]));
            }
            continue;
        }
        let idx = push_unique(&mut targets, v);
        collation.push(json!([idx, ty, ord]));
    }
    // The outputs come first in `targets`, so a key on one of them has its position.
    unwritten.extend(collation.iter().cloned());
    refuse_slice_over_dropped_order(q, &unwritten, out_cols.len())?;

    // Every key was already an output value (`ORDER BY t.a` over `SELECT t.a`): nothing was
    // appended, so the trim would be the identity and the `Sort` can stand on the body directly —
    // the shape [`collation`] gives the same ordering spelled as an output name or position.
    if targets.len() == out_cols.len() {
        return Ok(json!({
            "sort": { "collation": collation, "limit": limit, "offset": offset, "source": rel }
        }));
    }

    let extended = json!({ "project": { "target": targets, "source": source } });
    let sorted = json!({
        "sort": { "collation": collation, "limit": limit, "offset": offset, "source": extended }
    });
    // Trim the appended keys back off, so the query's output columns are the ones it declared.
    let trim: Vec<Value> = out_cols
        .iter()
        .enumerate()
        .map(|(i, (_, t))| json!({ "column": base + i, "type": t }))
        .collect();
    Ok(json!({ "project": { "target": trim, "source": sorted } }))
}

/// In the MySQL dialect: refuse an `ORDER BY` key of a `SELECT DISTINCT` (`q`) that is an expression
/// whose value `v` an output column holds, where no select item of that value is written as it.
///
/// MySQL matches such a key with the select items as each is written ([`mysql_spelling`]) and
/// rejects the query where none is (ERROR 3065): `SELECT DISTINCT d = DATE '2019-01-05' AS x … ORDER
/// BY d = '2019-01-05'`. A key that holds a query it matches with no item ([`holds_query`]), and
/// takes where the key reads only columns the select list holds; that is refused here, at the cost
/// of a proof. A select list with a wildcard is not followed, and refused; a key that is
/// an output name or position is the output column to both. `targets` begins with the values of
/// the output columns, of which there are as many as `out_cols`.
fn mysql_distinct_order_key(q: &Query, key: &Expr, out_cols: &OutCols, targets: &[Value], v: &Value) -> Result<()> {
    let OrderKey::Input(e) = resolve_order_key(key, out_cols, "ORDER BY")? else { return Ok(()) };
    let SetExpr::Select(s) = q.body.as_ref() else { return Ok(()) };
    let items: Option<Vec<&Expr>> = s.projection.iter().map(item_expr).collect();
    let spelled = mysql_spelling(e);
    let found = !holds_query(e)
        && items.is_some_and(|items| {
            items.len() == out_cols.len()
                && items.iter().zip(targets).any(|(x, t)| t == v && mysql_spelling(x) == spelled)
        });
    if found || !targets[..out_cols.len().min(targets.len())].contains(v) {
        return Ok(());
    }
    Err(unsupported(format!(
        "in the MySQL dialect, the ORDER BY key {e} of a SELECT DISTINCT, which no select item is written as: MySQL \
         matches the key with the select list as each is written, and rejects the query where none is"
    )))
}

/// The `(limit, offset)` counts a query slices by, or `None` if it takes no slice.
///
/// `OFFSET` alone is a slice: it drops rows, so the order it drops them in is observable. `LIMIT`
/// alone is too, with no offset.
fn row_slice(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    outer: &[Binding],
) -> Result<Option<(Option<Value>, Option<Value>)>> {
    use sqlparser::ast::LimitClause;

    let (mut limit, mut offset) = (None, None);
    match &q.limit_clause {
        None => {}
        Some(LimitClause::LimitOffset { limit: l, offset: o, limit_by }) => {
            // ClickHouse `LIMIT n BY expr` keeps n rows *per group* — a different operator.
            if !limit_by.is_empty() {
                return Err(unsupported("LIMIT ... BY"));
            }
            limit = l.as_ref().map(|l| count(cat, fns, l, outer)).transpose()?;
            offset = o.as_ref().map(|o| count(cat, fns, &o.value, outer)).transpose()?;
        }
        // MySQL `LIMIT offset, limit`.
        Some(LimitClause::OffsetCommaLimit { offset: o, limit: l }) => {
            limit = Some(count(cat, fns, l, outer)?);
            offset = Some(count(cat, fns, o, outer)?);
        }
    }

    if let Some(f) = &q.fetch {
        // `WITH TIES` returns a variable number of rows, so the count is not the row count.
        if f.with_ties {
            return Err(unsupported("FETCH ... WITH TIES"));
        }
        if f.percent {
            return Err(unsupported("FETCH ... PERCENT"));
        }
        // `OFFSET n ROWS FETCH NEXT m ROWS ONLY` splits across both fields, so a FETCH alongside an
        // OFFSET-only LIMIT clause is standard. A FETCH alongside an actual LIMIT is contradictory.
        if limit.is_some() {
            return Err(unsupported("both LIMIT and FETCH"));
        }
        // Bare `FETCH FIRST ROW ONLY` means one row.
        limit = Some(match &f.quantity {
            Some(e) => count(cat, fns, e, outer)?,
            None => json!({ "operator": "1", "operand": [], "type": "INTEGER" }),
        });
    }

    Ok(takes_row_slice(q).then_some((limit, offset)))
}

/// Whether [`row_slice`] finds a slice in `q`, read off the tree: a `LIMIT` or an `OFFSET` with a
/// count, or a `FETCH`. [`row_slice`] answers with this, so the two cannot disagree, and
/// [`drops_subquery_order`] needs the answer without lowering a count.
fn takes_row_slice(q: &Query) -> bool {
    use sqlparser::ast::LimitClause;

    let limited = match &q.limit_clause {
        None => false,
        Some(LimitClause::LimitOffset { limit, offset, .. }) => limit.is_some() || offset.is_some(),
        Some(LimitClause::OffsetCommaLimit { .. }) => true,
    };
    limited || q.fetch.is_some()
}

/// Whether lowering `q` drops the `ORDER BY` of a query nested anywhere inside it: a subquery, a
/// derived table or a parenthesized branch whose own level takes no row slice, and whose `ORDER BY`
/// no `DISTINCT ON` of that level reads. [`apply_pagination`] drops exactly those, and says why that
/// is not always harmless.
///
/// Read off the tree, and over every query inside `q`, including one in an expression nothing
/// lowers (an `ORDER BY` key of a query that takes no slice), which can only count more. `q`'s own
/// `ORDER BY` is not counted.
pub(crate) fn drops_subquery_order(q: &Query) -> bool {
    use sqlparser::ast::{Visit, Visitor};

    /// Skips the query the walk starts at, which is the first one it meets.
    struct Find {
        root: bool,
    }
    impl Visitor for Find {
        type Break = ();

        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            if std::mem::replace(&mut self.root, false) {
                return ControlFlow::Continue(());
            }
            if order_unread(q) {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        }
    }
    q.visit(&mut Find { root: true }).is_break()
}

/// Whether `q`, a query inside another, has an `ORDER BY` the lowering drops unread: its own level
/// takes no row slice, and no `DISTINCT ON` of that level reads the order ([`apply_pagination`]).
pub(crate) fn order_unread(q: &Query) -> bool {
    use sqlparser::ast::OrderByKind;

    let ordered =
        q.order_by.as_ref().is_some_and(|o| !matches!(&o.kind, OrderByKind::Expressions(keys) if keys.is_empty()));
    let distinct_on = matches!(q.body.as_ref(), SetExpr::Select(s) if matches!(s.distinct, Some(Distinct::On(_))));
    ordered && !takes_row_slice(q) && !distinct_on
}

/// A `LIMIT`/`OFFSET` count, lowered as an ordinary expression against an empty scope.
///
/// The prover evaluates the count with `env.eval` like any other expression (`relation.rs:445`), so
/// it need not be a literal — and it must not be restricted to one, because the overwhelmingly
/// common shape in real query logs is `LIMIT $3`, which [`crate::casts::substitute_params`] has
/// already rewritten to the nullary constant `qp3(0)` by the time lowering runs.
///
/// The scope is empty on purpose. A count cannot reference a column, so there is nothing to resolve
/// against; passing the body's scope would silently accept `LIMIT a` as a column reference.
///
/// Only the interpreted cases care what the count *is*: `partial.rs:124` compares the evaluated
/// argument structurally against literal `0` and `1`, so `qp3(0)` matches neither and the `limit`
/// `HOp` stays opaque. Two sides sharing a parameter share its symbol, so `LIMIT $3` proves against
/// `LIMIT $3`; `LIMIT $3` against `LIMIT $4` is two different symbols and simply goes unproved.
/// The count must come out `INTEGER`. `infer`'s pass 7b normally sees to that, but a parameter with
/// competing `Conf::Cast` evidence can still land elsewhere, and a count on any other sort is not a
/// weaker proof — it is a `SortDiffers` panic inside z3 the moment congruence asserts the two sides'
/// counts equal (the prover's absent-offset default is an `Int` literal, so even one side suffices).
/// Refusing is the conservative direction and keeps a frontend gap from presenting as a prover crash.
///
/// SOUNDNESS GUARD (#547): the empty scope is the right one only where nothing encloses the query.
/// A count may hold a query (`LIMIT (SELECT max(a) FROM u)`), and under an enclosing query, whose
/// rows `outer` is, that query numbers its own columns after theirs. Lowered here it numbered them
/// from 0, onto the enclosing row's columns. A count that is not closed is refused there, not
/// renumbered: QED proves two such counts that read different columns one count even when they
/// are numbered as it reads them, and sqleq-solver and cvc5 refused every slice probed in that
/// place.
fn count(cat: &Catalog, fns: &Fns, e: &Expr, outer: &[Binding]) -> Result<Value> {
    if !outer.is_empty() && !is_closed(e) {
        return Err(unsupported(
            "LIMIT/OFFSET count that holds a query or names a column, in a query that another encloses",
        ));
    }
    let v = lower_expr(cat, &Scope::empty(), fns, e)?;
    match ty_of(&v).as_str() {
        "INTEGER" => Ok(v),
        other => Err(unsupported(format!("LIMIT/OFFSET count typed {other}, not INTEGER"))),
    }
}

/// The collation for a sliced query: one entry per `ORDER BY` key, in clause order.
///
/// Empty is legal and meaningful — `LIMIT 5` with no `ORDER BY` lowers to a bare `limit` HOp.
///
/// An input-expression key of a plain or a `DISTINCT` select asks for [`sort_sandwich`], which
/// lowers it in the select's FROM scope. A grouped select's key is matched here instead, to the
/// select item whose value it is ([`grouped_position`]), as nothing above its `Group` can address
/// that scope. With no scope at all (`sortable` is `None`), it is matched to a select-list item
/// written the same way ([`projected_as`]).
fn collation(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    out_cols: &OutCols,
    sortable: Option<&SortScope>,
) -> Result<CollationPlan> {
    use sqlparser::ast::OrderByKind;

    let Some(order_by) = &q.order_by else { return Ok(CollationPlan::Direct(Vec::new())) };
    let keys = match &order_by.kind {
        OrderByKind::Expressions(keys) => keys,
        // `ORDER BY ALL` orders by every output column; the expansion is not worth guessing.
        OrderByKind::All(_) => return Err(unsupported("ORDER BY ALL")),
    };

    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        if key.with_fill.is_some() {
            return Err(unsupported("ORDER BY ... WITH FILL"));
        }
        let idx = match resolve_order_key(&key.expr, out_cols, "ORDER BY")? {
            OrderKey::Output(i) => i,
            OrderKey::Input(e) => {
                let found = match sortable {
                    Some(SortScope { outputs: SortOutputs::Widened | SortOutputs::Distinct(_), .. }) => None,
                    Some(SortScope { scope, outputs: SortOutputs::Grouped(items) }) => {
                        grouped_position(cat, fns, q, scope, items, out_cols, e)?
                    }
                    None => projected_as(q, e),
                };
                match found {
                    Some(i) => i,
                    None => return Ok(CollationPlan::NeedsExtension),
                }
            }
        };
        out.push(json!([idx, out_cols[idx].1, ord_string(&key.options)?]));
    }
    Ok(CollationPlan::Direct(out))
}

/// Whether a query's `ORDER BY` can be pointed straight at its output columns.
enum CollationPlan {
    /// Every key is an output column; the `Sort` stacks directly on the body.
    Direct(Vec<Value>),
    /// A key is an expression, or a column the projection drops. [`sort_sandwich`] widens the
    /// projection so the collation has something to address.
    NeedsExtension,
}

/// What one `ORDER BY` or `DISTINCT ON` key refers to, as Postgres reads it.
enum OrderKey<'e> {
    /// The query's own output column at this (0-based) position.
    Output(usize),
    /// An expression over the FROM clause, to be lowered in its scope.
    Input(&'e Expr),
}

/// Resolve one `ORDER BY` or `DISTINCT ON` key by Postgres's rules (`findTargetlistEntrySQL92`,
/// which `DISTINCT ON` shares with `ORDER BY`), in this order:
///
/// 1. an integer constant is a 1-based position in the select list, and another constant an
///    error in Postgres, an expression in MySQL ([`key_position`]);
/// 2. a *bare* name is the output column of that name, if there is one;
/// 3. anything else — a qualified name like `t.a` included, always — is an expression over the
///    FROM clause.
///
/// The parser drops parentheses before Postgres looks, so `(1)` is still a position and `(a)` still
/// a bare name. Names compare as Postgres folds them (see [`fold_name`]): `A` is `a`, and neither is
/// the output column `"A"`.
///
/// Every caller shares this, and what each does with [`OrderKey::Input`] is its own business:
/// [`sort_sandwich`] and [`distinct_on`] lower it in the FROM scope, and so does [`collation`] for a
/// grouped select, to find the select item it is ([`grouped_position`]); with no FROM scope,
/// [`collation`] can only use a select-list item written the same way ([`projected_as`]).
///
/// Refused rather than resolved, because there is no answer that is right whichever way the
/// query meant it:
///
/// - a bare name that two output columns carry (Postgres accepts it only when the two are the
///   same expression, and raises otherwise);
/// - a bare name that matches no output column whose name is known, when one of the output columns
///   is an expression whose Postgres name this frontend cannot tell ([`expr_name`]): Postgres would
///   read the key as that column if the name were the same, and as an input column otherwise.
///
/// A wildcard needs no special case: `expand_projection` has already resolved `*` into named
/// columns by the time `out_cols` exists, so `SELECT * FROM t ORDER BY b` resolves like any other.
fn resolve_order_key<'e>(e: &'e Expr, out_cols: &OutCols, clause: &str) -> Result<OrderKey<'e>> {
    // A constant that is no position, such as `1.5`, Postgres rejects, and MySQL orders by.
    if let Some(n) = key_position(e, clause)? {
        return match usize::try_from(n - 1).ok().filter(|&i| i < out_cols.len()) {
            Some(i) => Ok(OrderKey::Output(i)),
            None => Err(schema(format!("{clause} position {n} out of range"))),
        };
    }
    if let Expr::Identifier(id) = crate::casts::unwrap_nested(e) {
        let name = fold_name(id);
        let mut found = out_cols.iter().enumerate().filter(|(_, (n, _))| !is_unnamed(n) && *n == name);
        match (found.next(), found.next()) {
            (Some((i, _)), None) => return Ok(OrderKey::Output(i)),
            // Which one the key means is a resolution question we decline rather than answer
            // arbitrarily. Widening the projection would not help: the ambiguity is in the name.
            // Postgres accepts the key when the two outputs are one expression and rejects it
            // otherwise; only their names are here, so the refusal is unsupported.
            (Some(_), Some(_)) => return Err(unsupported(format!("ambiguous {clause} key {name}"))),
            (None, _) => {}
        }
        if out_cols.iter().any(|(n, _)| is_unnamed(n)) {
            return Err(unsupported(format!("{clause} key {name} beside an output column whose name is not known")));
        }
    }
    Ok(OrderKey::Input(e))
}

/// The output position of a select-list item written exactly as the key `e`, if there is one.
///
/// For a key that is not an output name, Postgres lowers it in the FROM scope and then looks for a
/// select-list item that is the same expression (`findTargetlistEntrySQL99`). This is that rule
/// cut down to what can be checked without lowering: the same tree, in the same select, over the
/// same scope, is the same expression. Postgres also matches trees that differ only in spelling
/// (`t.a` against `a`); those find nothing here. A grouped select matches them by what they lower
/// to ([`grouped_position`]); a select with no FROM scope refuses them a level up, which is the
/// conservative side.
///
/// A wildcard item makes the item index stop being the output position, so a select carrying one
/// matches nothing.
fn projected_as(q: &Query, e: &Expr) -> Option<usize> {
    use crate::casts::unwrap_nested;
    let SetExpr::Select(s) = q.body.as_ref() else { return None };
    if s.projection.iter().any(|it| item_expr(it).is_none()) {
        return None;
    }
    let e = unwrap_nested(e);
    s.projection.iter().position(|it| item_expr(it).is_some_and(|x| unwrap_nested(x) == e))
}

/// The output position of the select item whose value a grouped select's `ORDER BY` key `e` is, if
/// there is one; `e` is an input expression ([`OrderKey::Input`]) and `items` the select's items
/// lowered in its FROM scope `scope` ([`grouped_items`]).
///
/// This is Postgres's rule in full, where [`projected_as`] is the part of it that needs no
/// lowering. Postgres lowers the key in the FROM scope and looks for a select-list item that is the
/// same expression, comparing the two as lowered, not as written (`findTargetlistEntrySQL99`), so
/// `ORDER BY t.a` is the item `a` when both read the column `a` of the relation `t`. Here the key is
/// lowered in the same scope as the items and compared with each. On a match the `Sort` points at
/// that output column, exactly as for `ORDER BY 1`. On none, Postgres orders by a value of the key's
/// own, which would have to be added to the grouped output; that is not done, and
/// [`apply_pagination`] refuses the query. That costs the pairs whose key is grouped but not
/// selected, and never reads a key as another column.
///
/// # Why a match is that output column
///
/// Output column `i` holds, for each group, the value of item `i`. An item with no aggregate in it
/// is lowered above the `Group` through the group keys alone ([`AggCtx::lower_post`] refuses a column
/// that is neither a key nor determined by one), so it takes one value in each group, and that value
/// is the item's expression on any row of the group. A key that lowers to the same IR in the same
/// scope is the same function of the row, so on every row of a group it takes that value too, and
/// ordering the groups by it is ordering them by column `i`. Two items that lower alike hold one
/// value in every group, so taking the first of them is no choice.
///
/// # By binding, never by name
///
/// In the IR a column is its absolute level ([`crate::scope`]), the position of one column of one
/// relation instance, and its name is not there at all. So `x.a` and `y.a` under
/// `t AS x JOIN t AS y` are two levels, and so are an enclosing query's `t.a` and the subquery's own
/// `a`: two lowered values are equal only when they read the same columns of the same instances.
/// Matching by name instead, the last part of `t.a` against the item `u.a`, orders
/// `SELECT u.a … ORDER BY t.a` by `u.a`.
///
/// # A key with an aggregate in it
///
/// It has no value over the FROM scope, and [`lower_expr`] refuses one there, so it is matched only
/// to an item written the same way. Every key is tried that way first, which keeps the position
/// [`projected_as`] gave before there was a second way; when both find one, the two items lower
/// alike, so it is the same value.
fn grouped_position(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    scope: &Scope,
    items: &[Option<Value>],
    out_cols: &OutCols,
    e: &Expr,
) -> Result<Option<usize>> {
    // In the MySQL dialect only an item written as the key is the key ([`mysql_spelling`]), and
    // none that holds a query ([`holds_query`]).
    let spelled = |i: usize| {
        crate::dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: true })
            || (!holds_query(e)
                && matches!(q.body.as_ref(), SetExpr::Select(s)
                    if s.projection.get(i).and_then(item_expr).is_some_and(|x| mysql_spelling(x) == mysql_spelling(e))))
    };
    if let Some(i) = projected_as(q, e).filter(|&i| spelled(i)) {
        return Ok(Some(i));
    }
    // One item per output column, which [`lower_aggregate`] sees to by refusing a wildcard; checked
    // anyway, since the position is used as a column index.
    if contains_agg(fns, e) || items.len() != out_cols.len() {
        return Ok(None);
    }
    let v = lower_expr(cat, scope, fns, e)?;
    Ok(items.iter().enumerate().position(|(i, it)| it.as_ref() == Some(&v) && spelled(i)))
}

/// The direction tag for one collation entry.
///
/// Both defaults are resolved rather than passed through, so that `ORDER BY a` and
/// `ORDER BY a ASC NULLS LAST` — the same ordering, spelled two ways — produce the same tag and can
/// be proved equal.
///
/// Null placement is folded in because the collation tuple has nowhere else to put it: its three
/// fields are index, type, and this string. Leaving it out would make `NULLS FIRST` and `NULLS LAST`
/// mint the same symbol and prove equal, which is a false-proof channel. Postgres defaults are
/// `NULLS LAST` for ascending and `NULLS FIRST` for descending.
///
/// `USING <operator>` is refused: its direction is whatever the operator's btree class says, and
/// reading it as the ascending default would let `USING >` prove equal to `ASC`.
pub(crate) fn ord_string(o: &sqlparser::ast::OrderByOptions) -> Result<String> {
    use sqlparser::ast::OrderBySort;
    let desc = match &o.sort {
        None | Some(OrderBySort::Asc) => false,
        Some(OrderBySort::Desc) => true,
        Some(OrderBySort::Using(_)) => return Err(unsupported("ORDER BY ... USING <operator>")),
    };
    let dir = if desc { "DESCENDING" } else { "ASCENDING" };
    let nulls_first = o.nulls_first.unwrap_or(desc);
    Ok(format!("{dir} NULLS {}", if nulls_first { "FIRST" } else { "LAST" }))
}

/// The enclosing query's `ORDER BY`, threaded down for the one construct whose meaning depends on
/// it: `DISTINCT ON` (see [`distinct_on`]).
///
/// Nothing else in this module reads the clause — [`apply_pagination`] drops it when the query
/// takes no row slice, because bag semantics make the order immaterial to the query's own value (what
/// above it can still see a dropped one is on [`apply_pagination`]). For `DISTINCT ON` it is
/// observable at its own level: the clause is what picks the surviving row. The clause hangs off
/// the enclosing [`Query`] while `DISTINCT ON` hangs off the [`Select`], so it has to be carried.
///
/// `Unknown` is deliberately distinct from `Known(None)`. A `SELECT` reached through a set
/// operation is governed by an `ORDER BY` that belongs to the set operation rather than to it, and
/// reading that as "no ORDER BY" would hand two differently-ordered `DISTINCT ON`s the same symbol
/// — a false-proof channel. `Unknown` refuses instead of guessing.
#[derive(Clone, Copy)]
enum OrderCtx<'a> {
    Known(Option<&'a OrderBy>),
    Unknown,
}

/// What an enclosing `Sort` can do with an `ORDER BY` key that is an input expression rather than
/// an output column: the select's own FROM scope to lower it in, and, where the select's result
/// cannot be widened, the values its output columns hold over that scope. See [`sort_sandwich`]
/// and [`grouped_position`].
struct SortScope {
    scope: Scope,
    outputs: SortOutputs,
}

/// What a select's result gives an input-expression `ORDER BY` key, by what sits between its
/// output columns and the FROM relation.
enum SortOutputs {
    /// A plain select, whose projection sits directly on the FROM relation and is widened with the
    /// key ([`sort_sandwich`]).
    Widened,
    /// A `DISTINCT` or `DISTINCT ON` select, whose key has to be one of these values already: its
    /// output columns, lowered in the FROM scope.
    Distinct(Vec<Value>),
    /// A grouped select, whose key has to be the value of one of its select items already
    /// ([`grouped_position`]). One entry per item, in order: the item lowered in the FROM scope, or
    /// `None` for an item with an aggregate in it, which has no value there.
    Grouped(Vec<Option<Value>>),
}

/// Lower a set-expression body: a plain SELECT, a set operation, a parenthesized query, or VALUES.
fn lower_setexpr_ctx(
    cat: &Catalog,
    fns: &Fns,
    body: &SetExpr,
    outer: &[Binding],
    ord: OrderCtx,
) -> Result<(Value, OutCols, Option<SortScope>)> {
    match body {
        SetExpr::Select(s) => {
            if let Some(expanded) = expand_grouping_sets(cat, fns, s, outer)? {
                return lower_setexpr_ctx(cat, fns, &expanded, outer, ord);
            }
            lower_select_ctx(cat, fns, s, outer, ord)
        }
        // A parenthesized query carries its own ORDER BY; `ord` belongs to the enclosing one, and
        // its own `Sort` (if any) is already in place, so there is nothing left to widen.
        SetExpr::Query(q) => lower_query_ctx(cat, fns, q, outer).map(|(v, c)| (v, c, None)),
        SetExpr::SetOperation { op, set_quantifier, left, right } => {
            let (mut lv, mut lcols, _) = lower_setexpr_ctx(cat, fns, left, outer, OrderCtx::Unknown)?;
            let (mut rv, rcols, _) = lower_setexpr_ctx(cat, fns, right, outer, OrderCtx::Unknown)?;
            // Postgres resolves each output column to one type across both branches. The prover
            // takes the columns as they stand and asserts that every branch matches the first, so
            // each column is given one type here, or the pair is refused.
            if lcols.len() != rcols.len() {
                return Err(schema(format!(
                    "each set operation query must have the same number of columns ({} and {})",
                    lcols.len(),
                    rcols.len()
                )));
            }
            let base = Scope::outer_width(outer);
            let mut rcols = rcols;
            for j in 0..lcols.len() {
                let ct = unify_set_column([(&mut lv, &mut lcols), (&mut rv, &mut rcols)], j, base)?;
                lcols[j].1 = ct.clone();
                rcols[j].1 = ct;
            }
            let all = matches!(set_quantifier, SetQuantifier::All | SetQuantifier::AllByName);
            let rel = match op {
                SetOperator::Union => {
                    let u = json!({ "union": [lv, rv] });
                    if all { u } else { json!({ "distinct": u }) }
                }
                // The prover's Intersect/Except are set-semantics (squash); the ALL forms keep
                // multiplicities, their own nodes, which a prover without bags refuses.
                SetOperator::Intersect if all => json!({ "intersectAll": [lv, rv] }),
                SetOperator::Intersect => json!({ "intersect": [lv, rv] }),
                // MINUS is a non-standard synonym for EXCEPT.
                SetOperator::Except | SetOperator::Minus if all => json!({ "exceptAll": [lv, rv] }),
                SetOperator::Except | SetOperator::Minus => json!({ "except": [lv, rv] }),
            };
            Ok((rel, lcols, None))
        }
        SetExpr::Values(v) => lower_values(cat, fns, v, outer).map(|(r, c)| (r, c, None)),
        other => Err(unsupported(format!("query body {other:?}"))),
    }
}

/// `VALUES (...), (...)` -> a prover `Values` relation, where every cell is closed.
///
/// SOUNDNESS GUARD (#546): a cell that names a column or holds a query is not a `Values` cell.
/// It is evaluated where the list stands, with the rows of every enclosing query in scope, and a
/// query inside it numbers its own columns after theirs. Lowered in an empty scope, as a closed
/// cell is, the query inside `VALUES (COALESCE((SELECT max(a) FROM u), 0))` numbered `u`'s
/// columns from 0, which under a query over `x` are `x`'s: the two plans for `max(a)` and
/// `max(b)` both read `x`'s first column, and the provers proved them one.
///
/// So a list with such a cell is what Postgres says it is, each row the `FROM`-less `SELECT` of
/// its cells and the list their `UNION ALL`: a projection over the one-row `singleton` for each
/// row, lowered in the enclosing scope as [`lower_fromless_select`] lowers its own, in the types
/// the list gives its columns. `outer` is that scope: the bindings a `SELECT` standing where the
/// list stands would see.
fn lower_values(cat: &Catalog, fns: &Fns, v: &Values, outer: &[Binding]) -> Result<(Value, OutCols)> {
    if v.rows.is_empty() {
        return Err(unsupported("empty VALUES"));
    }
    let closed = v.rows.iter().flat_map(|row| row.iter()).all(is_closed);
    let scope = match closed {
        true => Scope::empty(),
        false => Scope {
            binds: outer.to_vec(),
            inner_count: 0,
            base: Scope::outer_width(outer),
            merged: Vec::new(),
            merged_outer: false,
            retyped: Vec::new(),
            coalesced: Vec::new(),
        },
    };
    // As in a `FROM`-less `SELECT`: an aggregate in a row has no rows of its own to fold over.
    if !closed && v.rows.iter().flat_map(|row| row.iter()).any(|e| contains_agg(fns, e)) {
        return Err(unsupported("aggregate in a VALUES list"));
    }
    let mut content: Vec<Vec<Value>> = v
        .rows
        .iter()
        .map(|row| row.iter().map(|e| lower_expr(cat, &scope, fns, e)).collect::<Result<Vec<_>>>())
        .collect::<Result<Vec<_>>>()?;
    if content.iter().any(|row| row.len() != content[0].len()) {
        return Err(schema("VALUES lists must all be the same length"));
    }
    // Postgres gives each column one type across its rows, and the prover asserts that every row
    // holds the schema's type. A NULL or an untyped parameter is read as the column's type, a string
    // literal as an integer or boolean one, and an integer beside a numeric one is converted to it;
    // any other difference is refused.
    let mut schema_tys: Vec<String> = Vec::with_capacity(content[0].len());
    for j in 0..content[0].len() {
        let voters: Vec<String> = content
            .iter()
            .map(|row| &row[j])
            .filter(|c| !takes_any_type(c) && !is_string_literal(c))
            .map(ty_of)
            .collect();
        let ct = match voters.first() {
            None if content.iter().any(|row| is_string_literal(&row[j])) => "VARCHAR".to_string(),
            None => ty_of(&content[0][j]),
            Some(first) => {
                let mut ct = first.clone();
                for b in &voters[1..] {
                    ct = column_type(&ct, b).ok_or_else(|| {
                        unsupported(format!("VALUES column of type {ct} holding a {b}"))
                    })?;
                }
                ct
            }
        };
        for row in &mut content {
            let cell = &row[j];
            let t = ty_of(cell);
            if t == ct || (is_opaque(&t) && is_opaque(&ct) && !is_null_lit(cell)) {
                continue;
            }
            if !flexible_cell(cell, &ct) && !(is_integer_in_real(&t, &ct)) {
                return Err(unsupported(format!("VALUES column of type {ct} holding a {t}")));
            }
            row[j] = take_type(row[j].take(), &ct);
        }
        schema_tys.push(ct);
    }
    let out_cols: OutCols =
        schema_tys.iter().enumerate().map(|(i, t)| (unnamed(i), t.clone())).collect();
    if closed {
        return Ok((json!({ "values": { "schema": schema_tys, "content": content } }), out_cols));
    }
    // One row is the `FROM`-less `SELECT` of its cells, and is read as that is.
    if let ([row], true) = (content.as_slice(), outer.is_empty()) {
        if let Some(group) = row_of_aggregates(row) {
            return Ok((group, out_cols));
        }
    }
    // The IR's `union` takes two branches: the rows are added one at a time, in their order.
    let rows = content.into_iter().map(|row| json!({ "project": { "target": row, "source": "singleton" } }));
    let list = rows.reduce(|list, row| json!({ "union": [list, row] })).expect("the list has a row");
    Ok((list, out_cols))
}

/// Whether `cell` takes any type a column needs without a conversion: a NULL is the null of any
/// type, and an untyped parameter is a value of whatever type it is used at.
fn takes_any_type(cell: &Value) -> bool {
    is_null_lit(cell) || is_untyped_param(cell)
}

/// Whether `cell` takes the type `ct` without a conversion that has a meaning to the prover: one that
/// [`takes_any_type`], or a string literal read as an integer or a boolean.
fn flexible_cell(cell: &Value, ct: &str) -> bool {
    takes_any_type(cell) || (is_string_literal(cell) && matches!(ct, "INTEGER" | "BOOLEAN"))
}

/// `cell` as a value of type `ct`: an untyped parameter relabelled, anything else through [`cast_to`],
/// which relabels a NULL and reads a string literal.
fn take_type(mut cell: Value, ct: &str) -> Value {
    if is_untyped_param(&cell) {
        cell["type"] = json!(ct);
        return cell;
    }
    cast_to(cell, ct)
}

/// An INTEGER cell in a REAL column: `cast_to` makes it a `CAST`, exact in Postgres (an integer to a
/// numeric) and in both provers.
fn is_integer_in_real(t: &str, ct: &str) -> bool {
    t == "INTEGER" && ct == "REAL"
}

/// The one type of a column holding values of types `a` and `b`, or `None` where the pair is
/// refused. Only INTEGER beside REAL is converted. A temporal pair, a pair a column's `=` is not the
/// same under ([`hides_coarse`]), two types of different sorts, or an opaque type beside another
/// type is refused: Postgres errors on most of those, and the rest would need a conversion keyed on
/// the opaque value's own shape.
fn column_type(a: &str, b: &str) -> Option<String> {
    if a == b {
        return Some(a.to_string());
    }
    if matches!((a, b), ("INTEGER", "REAL") | ("REAL", "INTEGER")) {
        return Some("REAL".to_string());
    }
    if temporal_mismatch(a, b) || hides_coarse(a, b) {
        return None;
    }
    (is_opaque(a) && is_opaque(b)).then(|| a.to_string())
}

/// The cells column `j` of a branch is made of, when every one of them is written out in the
/// branch's own projections: through a `UNION`/`INTERSECT`/`EXCEPT` and a `DISTINCT` over them, not
/// through anything that refers to the column by position or type (a sort, a limit, a scan).
fn branch_cells(rel: &Value, j: usize) -> Option<Vec<&Value>> {
    let (kind, body) = rel.as_object()?.iter().next()?;
    match kind.as_str() {
        "project" => body["target"].as_array()?.get(j).map(|c| vec![c]),
        "values" => body["content"].as_array()?.iter().map(|row| row.get(j)).collect(),
        "distinct" => branch_cells(body, j),
        "union" | "intersect" | "except" | "intersectAll" | "exceptAll" => {
            let mut all = Vec::new();
            for r in body.as_array()? {
                all.extend(branch_cells(r, j)?);
            }
            Some(all)
        }
        _ => None,
    }
}

/// Convert every cell of column `j` of a branch to `ct`, after [`branch_cells`] said they are all
/// there to convert.
fn convert_branch_cells(rel: &mut Value, j: usize, ct: &str) {
    let Some((kind, body)) = rel.as_object_mut().and_then(|m| m.iter_mut().next()) else { return };
    match kind.as_str() {
        "project" => {
            if let Some(c) = body["target"].get_mut(j) {
                *c = take_type(c.take(), ct);
            }
        }
        "values" => {
            for row in body["content"].as_array_mut().into_iter().flatten() {
                if let Some(c) = row.get_mut(j) {
                    *c = take_type(c.take(), ct);
                }
            }
            if let Some(t) = body["schema"].get_mut(j) {
                *t = json!(ct);
            }
        }
        "distinct" => convert_branch_cells(body, j, ct),
        "union" | "intersect" | "except" | "intersectAll" | "exceptAll" => {
            for r in body.as_array_mut().into_iter().flatten() {
                convert_branch_cells(r, j, ct);
            }
        }
        _ => {}
    }
}

/// Give column `j` of the two branches of a set operation one type and return it, or refuse the
/// pair. Each branch comes with its output columns.
///
/// A branch whose cells for the column are all NULL or untyped parameters takes the other branch's
/// type ([`takes_any_type`]). One whose cells are all those or string literals takes an integer or
/// boolean type from the other, as Postgres reads an `unknown` literal. An INTEGER branch beside a
/// REAL one is converted to REAL, in either order; the column is then REAL throughout, so what
/// [`hides_coarse`] guards against does not arise. Where the INTEGER branch's cells are not all
/// written out in its own projections, the branch is wrapped in one that converts the column, as
/// [`widen_in_subquery`] does; `base` is the width of the enclosing rows its column numbers start
/// after. Everything else [`column_type`] refuses is refused.
fn unify_set_column(mut branches: [(&mut Value, &mut OutCols); 2], j: usize, base: usize) -> Result<String> {
    let (a, b) = (branches[0].1[j].1.clone(), branches[1].1[j].1.clone());
    if a == b {
        return Ok(a);
    }
    let refuse = || unsupported(format!("set operation over columns of type {a} and {b}"));
    // A side whose cells are all NULL, then all NULL or literals, takes the other side's type.
    for null_only in [true, false] {
        for (this, other) in [(1, 0), (0, 1)] {
            let ct = if other == 0 { &a } else { &b };
            let takes = branch_cells(branches[this].0, j).is_some_and(|c| {
                c.iter().all(|x| if null_only { takes_any_type(x) } else { flexible_cell(x, ct) })
            });
            if takes {
                convert_branch_cells(branches[this].0, j, ct);
                return Ok(ct.clone());
            }
        }
    }
    let ct = column_type(&a, &b).ok_or_else(refuse)?;
    for (rel, cols) in branches.iter_mut() {
        let t = cols[j].1.clone();
        if t == ct || (is_opaque(&t) && is_opaque(&ct)) {
            continue;
        }
        if branch_cells(rel, j).is_none() {
            let target: Vec<Value> =
                cols.iter().enumerate().map(|(k, (_, t))| json!({ "column": base + k, "type": t })).collect();
            **rel = json!({ "project": { "target": target, "source": rel.take() } });
        }
        convert_branch_cells(rel, j, &ct);
    }
    Ok(ct)
}

/// Whether `e` is *closed*: no column reference and no nested query anywhere inside it.
///
/// The walk is the derived AST visitor rather than a hand-written match on purpose. Every caller
/// uses this as a soundness guard, so the failure mode that matters is missing a variant — and a
/// hand-written match silently misses every variant added by a parser upgrade.
pub(crate) fn is_closed(e: &Expr) -> bool {
    visit_expressions(e, |x| match x {
        Expr::Identifier(_)
        | Expr::CompoundIdentifier(_)
        | Expr::CompoundFieldAccess { .. }
        | Expr::Subquery(_)
        | Expr::Exists { .. }
        | Expr::In { target: InTarget::Subquery(_) | InTarget::Table { .. }, .. }
        | Expr::AnyOp { .. }
        | Expr::AllOp { .. } => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    })
    .is_continue()
}

/// A `FROM`-less `SELECT e1, ..., en`: one row, no input relation.
///
/// When every expression is closed it is `VALUES (e1, ..., en)`, which is how it is emitted. The
/// prover evaluates a `Values` row's content one level *above* the row itself
/// (`Env(.., lvl + scope.len())`), so a correlated column or a nested subquery there would have to
/// be numbered differently than everywhere else in the frontend. Such a projection goes over the
/// prover's one-row, zero-column `singleton` instead, where the targets see the enclosing row and
/// nothing else -- the scope a `FROM` with no items would have.
fn lower_fromless_select(cat: &Catalog, fns: &Fns, s: &Select, outer: &[Binding]) -> Result<(Value, OutCols)> {
    // Every remaining clause needs a source row to mean anything; none of them are degenerate
    // enough to just drop, so a FROM-less SELECT carrying one is refused.
    if s.selection.is_some() || s.having.is_some() || !group_by_empty(s) || s.distinct.is_some() {
        return Err(unsupported("FROM-less SELECT with WHERE/GROUP BY/HAVING/DISTINCT"));
    }
    let mut items: Vec<(&Expr, String)> = Vec::new();
    for (idx, item) in s.projection.iter().enumerate() {
        let (e, name) = match item {
            SelectItem::UnnamedExpr(e) => (e, expr_name(e, idx)),
            SelectItem::ExprWithAlias { expr, alias } => (expr, fold_name(alias)),
            // A bare `*` has nothing to expand against, and Postgres rejects it; `t.*` can still
            // name an enclosing query's binding.
            SelectItem::Wildcard(_) => return Err(schema("FROM-less SELECT *")),
            other => return Err(unsupported(format!("FROM-less SELECT projection {other:?}"))),
        };
        // An aggregate here has no rows to fold over; `contains_agg` keeps it out of both shapes,
        // where it would otherwise be emitted as if it were a scalar.
        if contains_agg(fns, e) {
            return Err(unsupported("aggregate in a FROM-less SELECT"));
        }
        items.push((e, name));
    }
    if items.is_empty() {
        return Err(unsupported("FROM-less SELECT with no projection"));
    }
    if items.iter().all(|(e, _)| is_closed(e)) {
        let empty = Scope::empty();
        let content = items.iter().map(|(e, _)| lower_expr(cat, &empty, fns, e)).collect::<Result<Vec<_>>>()?;
        let out_cols: OutCols = items.iter().zip(&content).map(|((_, n), v)| (n.clone(), ty_of(v))).collect();
        let schema: Vec<String> = content.iter().map(ty_of).collect();
        return Ok((json!({ "values": { "schema": schema, "content": [content] } }), out_cols));
    }
    let scope = Scope {
        binds: outer.to_vec(),
        inner_count: 0,
        base: Scope::outer_width(outer),
        merged: Vec::new(),
        merged_outer: false,
        retyped: Vec::new(),
        coalesced: Vec::new(),
    };
    let targets = items.iter().map(|(e, _)| lower_expr(cat, &scope, fns, e)).collect::<Result<Vec<_>>>()?;
    let out_cols: OutCols = items.iter().zip(&targets).map(|((_, n), v)| (n.clone(), ty_of(v))).collect();
    if outer.is_empty() {
        if let Some(group) = row_of_aggregates(&targets) {
            return Ok((group, out_cols));
        }
    }
    Ok((json!({ "project": { "target": targets, "source": "singleton" } }), out_cols))
}

/// A row of scalar subqueries that each aggregate one source with no `GROUP BY`, as the one
/// aggregation it is (issue #415): `SELECT (SELECT min(a) FROM t WHERE p), (SELECT max(b) FROM t
/// WHERE p)` is `SELECT min(a), max(b) FROM t WHERE p`. `None` for any other row.
///
/// An aggregation with no keys returns exactly one row, whatever its source holds, so each
/// subquery is the value of that row and never the NULL of no row, and the `FROM`-less `SELECT`
/// around them is one row of those values. The one aggregation returns one row too, of the same
/// functions over the same bag of rows: every subquery's source is the same relation under its
/// own projection of the arguments, and the projections are put side by side. It is the plan the
/// frontend writes for the aggregates in one select list, argument for argument, so the two
/// spellings are one node to every prover.
///
/// Only where no enclosing row is in scope (the statement itself, a CTE, a derived table that is
/// not `LATERAL`): the relation then means the same thing under the subquery and in its place. And only where each function reads plain columns of its
/// own projection, which is all an aggregate's arguments are ([`AggCtx`]), so that moving them is
/// renumbering them. PostgreSQL only; [`first_row_as_extremum`] is read in SQLite as well.
fn row_of_aggregates(targets: &[Value]) -> Option<Value> {
    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: true }) {
        return None;
    }
    let mut source: Option<&Value> = None;
    let mut args: Vec<Value> = Vec::new();
    let mut functions: Vec<Value> = Vec::new();
    for t in targets {
        if t.get("operator")?.as_str()? != "$SCALAR_QUERY" || !t.get("operand")?.as_array()?.is_empty() {
            return None;
        }
        let group = t.get("query")?.get("group")?;
        if !group.get("keys")?.as_array()?.is_empty() {
            return None;
        }
        let [function] = group.get("function")?.as_array()?.as_slice() else {
            return None;
        };
        let project = group.get("source")?.get("project")?;
        let own = project.get("target")?.as_array()?;
        let from = project.get("source")?;
        if **source.get_or_insert(from) != *from {
            return None;
        }
        // The function, with its arguments numbered from where its projection now starts.
        let mut function = function.clone();
        for operand in function.get_mut("operand")?.as_array_mut()? {
            let o = operand.as_object_mut()?;
            if o.len() != 2 || !o.contains_key("type") {
                return None;
            }
            let at = o.get("column")?.as_u64()?;
            if at >= own.len() as u64 {
                return None;
            }
            o.insert("column".into(), json!(at + args.len() as u64));
        }
        args.extend(own.iter().cloned());
        functions.push(function);
    }
    let source = source?;
    Some(json!({
        "group": { "keys": [], "function": functions, "source": { "project": { "target": args, "source": source } } }
    }))
}

/// The scalar subquery `q`, lowered to `rel`, as the aggregate it is when it reads the first row
/// of its own sorted column (issue #415); `None` when it is not that, or when the frontend does
/// not lower the aggregate.
///
/// `(SELECT e FROM … ORDER BY e LIMIT 1)` is the least `e` of the rows it sorts, and `ORDER BY e
/// DESC` the greatest, which is what `(SELECT min(e) FROM …)` and `max(e)` say. The two are
/// lowered to one plan, the aggregate's, since no prover reads a `Sort` with a count. What makes
/// them one value:
///
/// * **Only under a scalar subquery.** A slice of no row and an aggregate's one row of NULL are
///   different relations, and the same scalar: NULL.
/// * **The slice is one row, from the top:** a literal `LIMIT 1` and no `OFFSET`.
/// * **The first key written is the one output column,** read off the lowered `Sort`, so by
///   name, alias or position alike, and after the keys that order nothing are gone
///   ([`DeadKeys`]): `ORDER BY tenant, e` under `WHERE tenant = $1` is `ORDER BY e`. Keys after
///   it choose among rows with one `e`, which is one value whichever is chosen. A key before it
///   that does order rows is another query: its first row is not the least `e`.
/// * **`NULLS LAST`, or no NULL to sort.** `min` and `max` skip NULLs, and so does a slice that
///   sorts them last: it reads a NULL only when there is nothing else, where the aggregate is
///   NULL too. Sorted first (`NULLS FIRST`, and `DESC` with nothing said), a NULL is the first
///   row, so that order is taken only where no row sorted has one: a top-level conjunct of the
///   `WHERE` says `e IS NOT NULL`, or `e` is a column declared `NOT NULL` of the one table the
///   select reads ([`sorts_a_not_null_column`]).
/// * **`e` is computed row by row:** no aggregate, window function or set-returning function,
///   and the level has no `DISTINCT`, `GROUP BY` or `HAVING`.
///
/// The ordering `ORDER BY` sorts by is the default one of the type, which is the one `min` and
/// `max` compare by: a key with a `COLLATE` or a `USING` is refused before a `Sort` is written.
/// The conjunct `e IS NOT NULL` is dropped from the aggregate's `WHERE`, where it filters
/// nothing the aggregate reads, so that the plan is the one `min(e)` has without it.
///
/// The aggregate is lowered from the statement itself, with its select item and its clauses
/// changed, and not built here, so it is the plan the frontend writes for `min(e)` or it is
/// nothing: what the frontend refuses of an aggregate leaves the slice as it was. Not in the
/// MySQL dialect, which has its own reader of the clause. In the SQLite dialect the reader has
/// written out where each key puts its NULLs, first in an ascending order, so the test above is
/// of SQLite's order; and SQLite's `MIN` and `MAX` compare as its `ORDER BY` does, numbers by
/// their value and strings by their bytes, over rows whose values are of one kind.
fn first_row_as_extremum(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    outer: &[Binding],
    rel: &Value,
    ty: &str,
) -> Option<Value> {
    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }) {
        return None;
    }
    // The plan: a `Sort` over the one output column, or one whose later keys were appended to
    // the select list and trimmed off again ([`sort_sandwich`]).
    let sort = match rel.get("sort") {
        Some(sort) => sort,
        None => {
            let trim = rel.get("project")?;
            let [only] = trim.get("target")?.as_array()?.as_slice() else {
                return None;
            };
            if only.get("column")?.as_u64()? != Scope::outer_width(outer) as u64 {
                return None;
            }
            trim.get("source")?.get("sort")?
        }
    };
    let limit = sort.get("limit")?;
    if !sort.get("offset")?.is_null()
        || limit.get("operator")?.as_str()? != "1"
        || !limit.get("operand")?.as_array()?.is_empty()
    {
        return None;
    }
    let first = sort.get("collation")?.as_array()?.first()?.as_array()?;
    if first.first()?.as_u64()? != 0 {
        return None;
    }
    let (aggregate, nulls_first) = match first.get(2)?.as_str()? {
        "ASCENDING NULLS LAST" => ("min", false),
        "ASCENDING NULLS FIRST" => ("min", true),
        "DESCENDING NULLS LAST" => ("max", false),
        "DESCENDING NULLS FIRST" => ("max", true),
        _ => return None,
    };

    // The statement: one item computed row by row, and nothing else that makes rows.
    if q.with.is_some() || q.fetch.is_some() || !q.locks.is_empty() || set_returning_call(q).is_some() {
        return None;
    }
    let SetExpr::Select(s) = q.body.as_ref() else {
        return None;
    };
    if s.distinct.is_some() || !group_by_empty(s) || s.having.is_some() || s.from.is_empty() {
        return None;
    }
    let [SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. }] = s.projection.as_slice() else {
        return None;
    };
    let windowed = visit_expressions(e, |x| match x {
        Expr::Function(f) if f.over.is_some() => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    });
    if contains_agg(fns, e) || windowed.is_break() {
        return None;
    }
    let not_null = Expr::IsNotNull(Box::new(e.clone()));
    let held = s.selection.as_ref().is_some_and(|w| has_conjunct(w, &not_null));
    if nulls_first && !held && !sorts_a_not_null_column(cat, Scope::outer_width(outer), sort) {
        return None;
    }

    // `SELECT min(e) FROM … WHERE …`, the rest of the statement as it was.
    let mut call =
        crate::parse::sql(&sqlparser::dialect::PostgreSqlDialect {}, &format!("SELECT {aggregate}(x)")).ok()?;
    let Some(sqlparser::ast::Statement::Query(shell)) = call.pop() else {
        return None;
    };
    let SetExpr::Select(mut shell) = *shell.body else {
        return None;
    };
    let Some(SelectItem::UnnamedExpr(Expr::Function(mut f))) = shell.projection.pop() else {
        return None;
    };
    let FunctionArguments::List(list) = &mut f.args else {
        return None;
    };
    let [arg] = list.args.as_mut_slice() else {
        return None;
    };
    *arg = FunctionArg::Unnamed(FunctionArgExpr::Expr(e.clone()));
    let mut select = (**s).clone();
    select.projection = vec![SelectItem::UnnamedExpr(Expr::Function(f))];
    select.selection = s.selection.as_ref().and_then(|w| without_conjunct(w, &not_null));
    let mut aggregated = q.clone();
    *aggregated.body = SetExpr::Select(Box::new(select));
    aggregated.order_by = None;
    aggregated.limit_clause = None;
    let (plan, cols) = lower_query_ctx(cat, fns, &aggregated, outer).ok()?;
    (cols.len() == 1 && cols[0].1 == ty && plan.get("group").is_some()).then_some(plan)
}

/// Whether the first column the slice `sort` returns is a column its table's DDL declares `NOT
/// NULL`, read straight off the one table the select scans, filtered or not: a value that is NULL
/// in no row sorted. The shape [`DeadKeys::of`] reads a select's source in. Anything else (a
/// join, whose outer side can pad a `NOT NULL` column with NULLs; a derived table; an enclosing
/// query's column) is not known to be that.
fn sorts_a_not_null_column(cat: &Catalog, base: usize, sort: &Value) -> bool {
    let read = || {
        let project = sort.get("source")?.get("project")?;
        let level = column_level(project.get("target")?.as_array()?.first()?)?;
        let source = project.get("source")?;
        let table = source.get("filter").and_then(|f| f.get("source")).unwrap_or(source);
        let table = cat.tables.get(table.get("scan")?.as_u64()? as usize)?;
        let at = usize::try_from(level).ok()?.checked_sub(base)?;
        Some(table.nullable.get(at) == Some(&false))
    };
    read().unwrap_or(false)
}

/// Whether `c` is a conjunct of `w`: `w` itself, or a conjunct of either side of an `AND`,
/// through parentheses.
fn has_conjunct(w: &Expr, c: &Expr) -> bool {
    match w {
        Expr::Nested(inner) => has_conjunct(inner, c),
        Expr::BinaryOp { left, op: BinaryOperator::And, right } => has_conjunct(left, c) || has_conjunct(right, c),
        _ => w == c,
    }
}

/// `w` without the conjunct `c` wherever it stands unparenthesized in the `AND`s at the top of
/// it; `None` when nothing is left. What is left is written as it was: `a AND c AND b` is `a AND
/// b`, the tree the parser builds for those two.
fn without_conjunct(w: &Expr, c: &Expr) -> Option<Expr> {
    match w {
        _ if w == c => None,
        Expr::BinaryOp { left, op: BinaryOperator::And, right } => {
            match (without_conjunct(left, c), without_conjunct(right, c)) {
                (Some(l), Some(r)) => {
                    Some(Expr::BinaryOp { left: Box::new(l), op: BinaryOperator::And, right: Box::new(r) })
                }
                (l, r) => l.or(r),
            }
        }
        _ => Some(w.clone()),
    }
}

fn lower_select_ctx(
    cat: &Catalog,
    fns: &Fns,
    s: &Select,
    outer: &[Binding],
    ord: OrderCtx,
) -> Result<(Value, OutCols, Option<SortScope>)> {
    // SOUNDNESS GUARDS: refuse result-changing clauses we don't faithfully lower.
    if s.top.is_some() {
        return Err(unsupported("TOP"));
    }
    if !s.sort_by.is_empty() || !s.cluster_by.is_empty() || !s.distribute_by.is_empty() {
        return Err(unsupported("SORT/CLUSTER/DISTRIBUTE BY"));
    }
    if s.qualify.is_some() {
        return Err(unsupported("QUALIFY"));
    }
    // `SELECT ... INTO t` is `CREATE TABLE t AS SELECT ...`: it returns no rows and creates a table.
    if s.into.is_some() {
        return Err(unsupported("SELECT ... INTO"));
    }
    if s.from.is_empty() {
        let (rel, cols) = lower_fromless_select(cat, fns, s, outer)?;
        return Ok((rel, cols, None));
    }

    let (scope, mut rel) = build_from_clause(cat, fns, &s.from, outer)?;

    if let Some(w) = &s.selection {
        let cond = lower_bool(cat, &scope, fns, w)?;
        rel = json!({ "filter": { "condition": cond, "source": rel } });
    }

    let aggregated = is_aggregated(fns, s);
    let (result, out_cols) = if aggregated {
        let order = match ord {
            OrderCtx::Known(o) => o,
            OrderCtx::Unknown => None,
        };
        lower_aggregate(cat, &scope, fns, rel, s, order)?
    } else if is_pure_wildcard(s) && !scope.hides_columns() && scope.merged.is_empty() {
        // `SELECT *` over the FROM relation *is* that relation — but only while every one of its
        // columns is visible. A system column is not, so taking the shortcut there would hand the
        // caller a relation one column wider than the shape it was just told the query has. Nor is
        // it once a `USING` has merged two columns into one: `expand_projection` refuses that `*`.
        (rel, scope.out_cols())
    } else {
        let proj = expand_projection(cat, &scope, fns, s)?;
        let targets: Vec<Value> = proj.iter().map(|(_, v)| v.clone()).collect();
        let cols: OutCols = proj.iter().map(|(n, v)| (n.clone(), ty_of(v))).collect();
        (json!({ "project": { "target": targets, "source": rel } }), cols)
    };

    // Only a projection sitting directly on the FROM relation can be widened with an ORDER BY key;
    // above a `DISTINCT`'s `Group` the key can only be an output value. An aggregate's output values
    // are not over the FROM scope at all, so a grouped select's key is matched to its items as they
    // read there. See [`sort_sandwich`] and [`grouped_position`].
    let outputs = match &s.distinct {
        _ if aggregated => SortOutputs::Grouped(grouped_items(cat, &scope, fns, s)),
        None | Some(Distinct::All) => SortOutputs::Widened,
        Some(_) => SortOutputs::Distinct(split_projection(&result, &out_cols, scope.base).0),
    };
    let (rel, cols) = apply_distinct(cat, fns, &scope, s, result, out_cols, ord, aggregated)?;
    Ok((rel, cols, Some(SortScope { scope, outputs })))
}

/// A grouped select's items lowered in its FROM scope, for [`grouped_position`]: `None` for one with
/// an aggregate in it, which [`lower_expr`] refuses there, and for a wildcard, which
/// [`lower_aggregate`] has already refused.
///
/// Any other item lowers. [`AggCtx::lower_post`] has just lowered the same expression in the same
/// scope, as it first asks whether the item is a group key ([`AggCtx::key_match`]), and an error there
/// would have refused the query. So the `ok()` loses nothing.
fn grouped_items(cat: &Catalog, scope: &Scope, fns: &Fns, s: &Select) -> Vec<Option<Value>> {
    s.projection
        .iter()
        .map(|it| item_expr(it).filter(|e| !contains_agg(fns, e)).and_then(|e| lower_expr(cat, scope, fns, e).ok()))
        .collect()
}

/// `SELECT DISTINCT` -> Group keyed on all output columns (matches Calcite's canonical form, where
/// `DISTINCT` and a no-aggregate `GROUP BY` become the same Aggregate node). `DISTINCT ON` goes to
/// [`distinct_on`].
///
/// The keys index the projection underneath, which is a binder of our own making — hence
/// [`Scope::base`], not a plain `0..n`.
#[allow(clippy::too_many_arguments)]
fn apply_distinct(
    cat: &Catalog,
    fns: &Fns,
    scope: &Scope,
    s: &Select,
    result: Value,
    out_cols: OutCols,
    ord: OrderCtx,
    aggregated: bool,
) -> Result<(Value, OutCols)> {
    let base = scope.base;
    match &s.distinct {
        // `SELECT ALL` keeps duplicates -> same as no DISTINCT.
        None | Some(Distinct::All) => Ok((result, out_cols)),
        Some(Distinct::Distinct) => {
            let keys: Vec<Value> = out_cols
                .iter()
                .enumerate()
                .map(|(i, (_, t))| json!({ "column": base + i, "type": t }))
                .collect();
            Ok((json!({ "group": { "keys": keys, "function": [], "source": result } }), out_cols))
        }
        Some(Distinct::On(keys)) => {
            distinct_on(cat, fns, scope, keys, result, out_cols, ord, aggregated)
        }
    }
}

/// `SELECT DISTINCT ON (k…) c₁…cₙ FROM src ORDER BY …` -> a `Group` on `k…` whose columns are
/// *uninterpreted* aggregates, trimmed back to `c₁…cₙ`.
///
/// # Why it cannot be given exact semantics
///
/// `DISTINCT ON` keeps one row per distinct key — *the first one under the query's `ORDER BY`*. It is
/// order-sensitive, and the prover's relational algebra is bag-semantic, so there is no faithful
/// encoding. That is the bind `Sort` is already in, and the answer is the same one
/// [`apply_pagination`] uses: emit an opaque operator and let the prover's memo key decide when two
/// of them are the same.
///
/// # The encoding, and why it needs no new prover node
///
/// The prover's `Relation` enum has no generic opaque-relation node, but it does have an opaque
/// *aggregate*: `relation.rs:417` falls through to `HOp(op, [], Lambda(inner_scope, body), ty)` for
/// any aggregate op it does not recognise, where `body` sums over the tuples of the group. So an
/// `AggCall` with an invented name already **is** an uninterpreted higher-order term over the group's
/// multiset of rows — exactly the thing "pick one row of this group" needs.
///
/// The shape mirrors [`lower_aggregate`], as a sandwich:
///
/// ```text
/// Project(trim) <- Group{ keys, one AggCall per output column } <- Project(outputs ++ order keys)
/// ```
///
/// The bottom projection is the one non-obvious part and it is load-bearing; see *obligation 1*. The
/// top one trims because the prover's `Group` yields `keys ++ columns` while `DISTINCT ON` yields
/// only the columns.
///
/// Three properties of that fallthrough are easy to lose:
///
/// - **`ignoreNulls` must be `false`.** It defaults to `true` in the prover, which wraps the body in
///   `[not null]` predicates on the inner variables — that would silently drop every candidate row
///   with a NULL in any column, and `DISTINCT ON` drops nothing.
/// - **`args` must have length ≥ 2**, or the single-argument branch just above the fallthrough emits
///   an *interpreted* `Aggr` instead. Passing the whole extended tuple all but guarantees it, and
///   [`distinct_on_args`] pads the one degenerate case.
/// - **Do not reuse `Sort`.** A `Sort` with no row slice bottoms out in `HOp("offset", [0], src)`,
///   and `offset(0, ·)` is *interpreted as the identity* in `partial.rs` — so a `Sort`-based encoding
///   would silently equate `DISTINCT ON (k) …` with the plain `SELECT`.
///
/// `Group` with a non-empty key list takes the `squash(sum(…))` branch at `relation.rs:427`, so the
/// empty-keys scalar-aggregation guard is not in play; `DISTINCT ON` always has at least one key.
///
/// # Soundness obligation 1: the ordering values must be *in* the term
///
/// Two sides collapse onto one term exactly when the op name, the arguments, the keys and the source
/// all agree — the last three structurally, and modulo everything the solver already knows about the
/// source. Everything that distinguishes one `DISTINCT ON` from another therefore has to be visible
/// in one of those four places, or two *different* operators compare equal.
///
/// The trap is that the `ORDER BY` is visible in none of them. A query taking no row slice never
/// builds a `Sort`, so the clause reaches this function and nowhere else. Naming it in the op name is
/// **not** enough, because identical clause text can resolve to different values:
///
/// ```text
/// A: SELECT DISTINCT ON (k) k, v FROM ev                            ORDER BY k, t DESC
/// B: SELECT DISTINCT ON (k) k, v FROM (SELECT k, v, -t AS t FROM ev) ORDER BY k, t DESC
/// ```
///
/// Both print `ORDER BY k, t DESC`, both project `(k, v)`, and both sit on a projection that has
/// already dropped `t` — so with only the outputs as arguments the two terms are identical, while A
/// takes the largest `t` of each group and B the smallest. That pair proves equal, wrongly.
///
/// The fix is the bottom projection: the `ORDER BY` key expressions are lowered, appended to it, and
/// passed as arguments alongside the outputs. The lambda then binds the ordering values, `-t` and `t`
/// are structurally different sources, and the two sides no longer unify. The op name is left holding
/// only what is genuinely not a value — for each key, *which argument* it is and in *which direction*
/// it sorts (see [`order_digest`]). That digest is built from resolved positions and canonicalized
/// directions rather than from clause text, so `ORDER BY t` and `ORDER BY ev.t ASC NULLS LAST` are the
/// same operator, as they should be.
///
/// With that in place the argument closes: if two `DISTINCT ON`s land on one term then their extended
/// projections are structurally equal — same outputs, same ordering values, in the same positions —
/// their key lists are equal, their sources are equal to the solver, and the digest pins the same
/// argument positions to the same directions. They are the same operator.
///
/// # Soundness obligation 2: per-column aggregates over-approximate, safely
///
/// Modelling each output column as its own uninterpreted aggregate lets a model draw column 1 from
/// one row of the group and column 2 from another — something the real operator never does. That
/// admits *more* behaviours than SQL, so it can only ever cause a failure to prove, never a false
/// proof. A pair proved under it is equal for the real operator too.
///
/// # `DISTINCT ON` with no `ORDER BY`
///
/// Postgres then picks an arbitrary row. Two such queries land on the same symbol and can be proved
/// equal, which reads the nondeterminism as "the same implementation makes the same choice on equal
/// inputs" — precisely the assumption `HOp("limit", …)` already makes for `LIMIT` without `ORDER BY`
/// (see [`apply_pagination`]). This inherits that convention rather than widening it.
#[allow(clippy::too_many_arguments)]
fn distinct_on(
    cat: &Catalog,
    fns: &Fns,
    scope: &Scope,
    keys: &[Expr],
    result: Value,
    out_cols: OutCols,
    ord: OrderCtx,
    aggregated: bool,
) -> Result<(Value, OutCols)> {
    // `DISTINCT ON` over a grouped query resolves its keys against the *post-aggregation* output,
    // not the FROM scope, so the key expressions lowered here would address the wrong tuple. Rare
    // enough not to be worth a second resolution path.
    if aggregated {
        return Err(unsupported("DISTINCT ON over an aggregate query"));
    }
    if keys.is_empty() {
        return Err(unsupported("DISTINCT ON with no keys"));
    }
    // Not the same as "no ORDER BY": see [`OrderCtx`]. Guessing here is a false-proof channel.
    let OrderCtx::Known(order_by) = ord else {
        return Err(unsupported("DISTINCT ON under a set operation"));
    };

    let base = scope.base;
    let (mut targets, source) = split_projection(&result, &out_cols, base);

    // Extend the projection with anything the operator depends on that the outputs do not already
    // carry: the DISTINCT ON keys, then the ORDER BY keys. `push_unique` reuses an existing column
    // when the lowered expression is already there, so the common case appends nothing.
    //
    // A key resolves as an `ORDER BY` key does (see [`resolve_order_key`]): `DISTINCT ON (1)` is
    // the first output column, not the constant 1, and a bare name is an output name first.
    let mut gkeys = Vec::with_capacity(keys.len());
    for k in keys {
        let v = order_key_value(cat, scope, fns, k, &targets, &out_cols, "DISTINCT ON")?;
        let ty = ty_of(&v);
        let idx = push_unique(&mut targets, v);
        gkeys.push(json!({ "column": base + idx, "type": ty }));
    }
    let digest = match order_by {
        Some(o) => order_digest(cat, scope, fns, o, &mut targets, &out_cols)?,
        None => String::new(),
    };

    let args = distinct_on_args(&targets, base);
    let funcs: Vec<Value> = out_cols
        .iter()
        .enumerate()
        .map(|(i, (_, t))| {
            json!({
                "operator": format!("DISTINCT_ON#{i}<{digest}>"),
                "operand": args,
                "type": t,
                "distinct": false,
                // See the soundness notes: the default is `true`, which would drop candidate rows.
                "ignoreNulls": false,
            })
        })
        .collect();

    let m = gkeys.len();
    let inner = json!({ "project": { "target": targets, "source": source } });
    let group = json!({ "group": { "keys": gkeys, "function": funcs, "source": inner } });
    // `Group` yields `keys ++ columns`; `DISTINCT ON` yields only the columns.
    let trim: Vec<Value> = out_cols
        .iter()
        .enumerate()
        .map(|(i, (_, t))| json!({ "column": base + m + i, "type": t }))
        .collect();
    Ok((json!({ "project": { "target": trim, "source": group } }), out_cols))
}

/// The argument list every `DISTINCT ON` aggregate is a lambda over: the whole extended tuple, so the
/// term ranges over exactly the candidate rows *and* the values that choose between them.
///
/// A one-column tuple is padded with a repeat of itself, because a single-argument `AggCall` whose
/// argument type equals its result type takes the *interpreted* `Aggr` branch at `relation.rs:414`
/// instead of the opaque fallthrough. The duplicate is inert — it adds a second bound variable
/// constrained to the same value — and it keeps the operator uninterpreted. Only a one-column
/// `DISTINCT ON` on its own output column with no `ORDER BY` gets that far.
fn distinct_on_args(targets: &[Value], base: usize) -> Vec<Value> {
    let mut args: Vec<Value> = targets
        .iter()
        .enumerate()
        .map(|(i, v)| json!({ "column": base + i, "type": ty_of(v) }))
        .collect();
    if args.len() == 1 {
        args.push(args[0].clone());
    }
    args
}

/// A relation's output expressions and the relation they are computed over.
///
/// A `Project` splits into exactly that. The only other relation reaching here is a bare `SELECT *`
/// body, which exposes its source columns positionally — the identity list over itself. (A `Group`
/// cannot reach here: [`distinct_on`] refuses aggregated queries first.)
fn split_projection(result: &Value, out_cols: &OutCols, base: usize) -> (Vec<Value>, Value) {
    let proj = result.get("project");
    let target = proj.and_then(|p| p.get("target")).and_then(|t| t.as_array());
    let source = proj.and_then(|p| p.get("source"));
    if let (Some(t), Some(s)) = (target, source) {
        return (t.clone(), s.clone());
    }
    let identity = out_cols
        .iter()
        .enumerate()
        .map(|(i, (_, t))| json!({ "column": base + i, "type": t }))
        .collect();
    (identity, result.clone())
}

/// Position of `v` in `targets`, appending it first if it is not already there.
fn push_unique(targets: &mut Vec<Value>, v: Value) -> usize {
    match targets.iter().position(|t| *t == v) {
        Some(i) => i,
        None => {
            targets.push(v);
            targets.len() - 1
        }
    }
}

/// A canonical string for an `ORDER BY` clause, naming the *argument positions* it orders by rather
/// than the text it was written as. Extends `targets` with any key it has to add.
///
/// One `pos:direction;` entry per key, in clause order. Positions are indices into the extended
/// projection, which both sides of a pair must share structurally for their terms to unify at all, so
/// they mean the same thing on both sides. Directions go through [`ord_string`], which resolves the
/// `ASC`/`NULLS` defaults, so `ORDER BY a` and `ORDER BY a ASC NULLS LAST` — one ordering spelled two
/// ways — digest identically and can be proved equal.
///
/// Clause forms whose effect is not captured by "value, direction, null placement" are refused rather
/// than digested to something that ignores them.
fn order_digest(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    ord: &OrderBy,
    targets: &mut Vec<Value>,
    out_cols: &OutCols,
) -> Result<String> {
    use sqlparser::ast::OrderByKind;

    if ord.interpolate.is_some() {
        return Err(unsupported("ORDER BY ... INTERPOLATE"));
    }
    let keys = match &ord.kind {
        OrderByKind::Expressions(keys) => keys,
        OrderByKind::All(_) => return Err(unsupported("ORDER BY ALL")),
    };
    let mut out = String::new();
    for key in keys {
        if key.with_fill.is_some() {
            return Err(unsupported("ORDER BY ... WITH FILL"));
        }
        let v = order_key_value(cat, scope, fns, &key.expr, targets, out_cols, "ORDER BY")?;
        let pos = push_unique(targets, v);
        out.push_str(&format!("{pos}:{};", ord_string(&key.options)?));
    }
    Ok(out)
}

/// The value one `ORDER BY` or `DISTINCT ON` key orders or groups by, lowered: the output value it
/// names, or the expression it is lowered in the FROM scope. See [`resolve_order_key`] for which;
/// getting the precedence backwards would silently order by the wrong value in
/// `SELECT b AS a FROM t ORDER BY a`, or in `... ORDER BY t.a`.
///
/// `targets` is read for an output column and is *not* extended here; the caller records the
/// position.
fn order_key_value(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    e: &Expr,
    targets: &[Value],
    out_cols: &OutCols,
    clause: &str,
) -> Result<Value> {
    match resolve_order_key(e, out_cols, clause)? {
        OrderKey::Output(i) => Ok(targets[i].clone()),
        OrderKey::Input(e) => lower_expr(cat, scope, fns, e),
    }
}

/// A join step in a FROM item's join tree. With both `on` and `precomputed` `None` this is an
/// unrestricted join (a `CROSS JOIN`, or the item's first factor), lowered to a join on `TRUE`. `on`
/// borrows the condition from the FROM AST (lifetime `'a`); `precomputed` carries one we built
/// ourselves, which is how `USING` arrives — its equalities are resolved against the two sides of
/// that one join rather than the finished scope. `upto` is how many bindings the tree has once this
/// step's factor is in: a parenthesized join brings several, so the step's index does not say
/// where its row ends.
struct Step<'a> {
    on: Option<&'a Expr>,
    kind: &'static str,
    precomputed: Option<Value>,
    upto: usize,
}

/// What one FROM factor brings into scope: one binding, or a parenthesized join's several, with
/// its relation and the `USING` names merged inside it.
struct Factor {
    binds: Vec<Binding>,
    rel: Value,
    merged: Vec<String>,
    merged_outer: bool,
    /// The merged names whose two sides may not be one value of one type ([`Scope::retyped`]).
    retyped: Vec<String>,
    coalesced: Vec<String>,
}

impl Factor {
    fn width(&self) -> usize {
        self.binds.iter().map(|b| b.cols.len()).sum()
    }
}

/// Build the resolution scope and relation tree for a whole FROM clause. `outer` are the
/// enclosing-query bindings; this query's own bindings are offset past them so de-Bruijn indices stay
/// absolute across nesting.
///
/// A comma binds looser than any `JOIN`. Postgres reads `FROM a, b RIGHT JOIN c ON p` as `a`
/// crossed with `b RIGHT JOIN c ON p`, and `p` — or a `USING` there — sees `b` and `c` but not `a`.
/// Folding every item and join into one left-deep chain instead would give
/// `(a CROSS JOIN b) RIGHT JOIN c ON p`, which keeps `c`'s rows when `a` is empty, and would let
/// `p` and `USING` reach `a`. So each comma item is lowered as its own join tree, exactly as a
/// parenthesized join is ([`join_tree_factor`]), and the items' trees are then cross-joined left
/// to right.
fn build_from_clause(
    cat: &Catalog,
    fns: &Fns,
    from: &[TableWithJoins],
    outer: &[Binding],
) -> Result<(Scope, Value)> {
    let base = Scope::outer_width(outer);
    let mut binds: Vec<Binding> = Vec::new();
    let mut offset = base;
    let mut merged: Vec<String> = Vec::new();
    let mut merged_outer = false;
    let mut retyped: Vec<String> = Vec::new();
    let mut coalesced: Vec<String> = Vec::new();
    let mut rel: Option<Value> = None;

    for item in from {
        let f = join_tree_factor(cat, fns, item, offset, outer)?;
        offset += f.width();
        merged.extend(f.merged);
        merged_outer |= f.merged_outer;
        retyped.extend(f.retyped);
        coalesced.extend(f.coalesced);
        binds.extend(f.binds);
        rel = Some(match rel {
            None => f.rel,
            Some(left) => {
                let cond = json!({ "operator": "TRUE", "operand": [], "type": "BOOLEAN" });
                json!({ "join": { "condition": cond, "left": left, "right": f.rel, "kind": "INNER" } })
            }
        });
    }
    let inner_count = binds.len();
    binds.extend(outer.iter().cloned()); // outer appended for correlated resolution only
    let scope = Scope { binds, inner_count, base, merged, merged_outer, retyped, coalesced };
    Ok((scope, rel.expect("non-empty FROM")))
}

/// One FROM item's join tree (a factor and the joins that follow it), lowered on its own against
/// the enclosing context, as a factor whose row starts at `offset`.
///
/// Its `ON` conditions and `USING` lists may name only its own tables, since Postgres hides the
/// item's FROM siblings from them, and its relation numbers its columns from the enclosing width,
/// like every other join input. Its bindings then move to where its columns sit in the enclosing
/// row. Both a comma item and a parenthesized join are lowered this way.
fn join_tree_factor(
    cat: &Catalog,
    fns: &Fns,
    item: &TableWithJoins,
    offset: usize,
    outer: &[Binding],
) -> Result<Factor> {
    let (inner, rel) = build_join_tree(cat, fns, item, outer)?;
    let shift = offset - Scope::outer_width(outer);
    let binds = inner.inner().iter().map(|b| Binding { offset: b.offset + shift, ..b.clone() }).collect();
    Ok(Factor {
        binds,
        rel,
        merged: inner.merged,
        merged_outer: inner.merged_outer,
        retyped: inner.retyped,
        coalesced: inner.coalesced,
    })
}

/// The scope and relation of one FROM item's join tree, numbered from the enclosing width: its
/// first factor, then each join in turn, as a left-deep chain (factors may be base tables, derived
/// tables or parenthesized joins).
fn build_join_tree<'a>(
    cat: &Catalog,
    fns: &Fns,
    item: &'a TableWithJoins,
    outer: &[Binding],
) -> Result<(Scope, Value)> {
    let base = Scope::outer_width(outer);
    let mut binds: Vec<Binding> = Vec::new();
    let mut leaves: Vec<Value> = Vec::new();
    let mut steps: Vec<Step<'a>> = Vec::new();
    let mut offset = base;
    let mut merged: Vec<String> = Vec::new();
    let mut merged_outer = false;
    let mut retyped: Vec<String> = Vec::new();
    let mut coalesced: Vec<String> = Vec::new();

    let f = from_factor(cat, fns, &item.relation, offset, outer)?;
    offset += f.width();
    merged.extend(f.merged);
    merged_outer |= f.merged_outer;
    retyped.extend(f.retyped);
    coalesced.extend(f.coalesced);
    binds.extend(f.binds);
    leaves.push(f.rel);
    steps.push(Step { on: None, kind: "INNER", precomputed: None, upto: binds.len() });
    for j in &item.joins {
        let f = from_factor(cat, fns, &j.relation, offset, outer)?;
        offset += f.width();
        let (kind, cond) = join_op(&j.join_operator)?;
        // `USING` is resolved here, against the bindings as they stand: its names are looked up
        // on the left of this join and on the factor being added, not through the whole scope.
        let (on, precomputed) = match cond {
            JoinCond::On(e) => (Some(e), None),
            JoinCond::Always => (None, None),
            JoinCond::Using(cols) => {
                // A name a `RIGHT` or `FULL` join has merged is a coalesce of its two sides,
                // which `using_condition` would read as whichever binding has the name first.
                if cols.iter().any(|c| coalesced.contains(c) || f.coalesced.contains(c)) {
                    return Err(unsupported("JOIN ... USING a column a RIGHT or FULL join already merged"));
                }
                let (c, two_types) = using_condition(cat, (&binds, &merged), (&f.binds, &f.merged), &cols)?;
                retyped.extend(two_types);
                if kind != "INNER" {
                    merged_outer = true;
                }
                if matches!(kind, "RIGHT" | "FULL") {
                    coalesced.extend(cols.iter().cloned());
                }
                merged.extend(cols);
                (None, Some(c))
            }
        };
        merged.extend(f.merged);
        merged_outer |= f.merged_outer;
        retyped.extend(f.retyped);
        coalesced.extend(f.coalesced);
        binds.extend(f.binds);
        leaves.push(f.rel);
        steps.push(Step { on, kind, precomputed, upto: binds.len() });
    }
    let inner_count = binds.len();
    binds.extend(outer.iter().cloned()); // outer appended for correlated resolution only
    let scope = Scope { binds, inner_count, base, merged, merged_outer, retyped, coalesced };
    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true }) {
        for step in &steps {
            if let Some(on) = step.on {
                sqlite_on_names_no_later_table(on, &scope.binds[step.upto..inner_count])?;
            }
        }
    }

    let mut rel: Option<Value> = None;
    for (i, step) in steps.iter().enumerate() {
        let leaf = leaves[i].clone();
        rel = Some(match rel {
            None => leaf,
            Some(left) => {
                let cond = match (&step.precomputed, step.on) {
                    (Some(c), _) => c.clone(),
                    // Only the bindings this join actually has in its row -- see [`Scope::prefix`].
                    (None, Some(on)) => lower_bool(cat, &scope.prefix(step.upto), fns, on)?,
                    (None, None) => json!({ "operator": "TRUE", "operand": [], "type": "BOOLEAN" }),
                };
                json!({ "join": { "condition": cond, "left": left, "right": leaf, "kind": step.kind } })
            }
        });
    }
    Ok((scope, rel.expect("a join tree has a first factor")))
}

/// In the SQLite dialect: refuses an `ON` that names a table after its join, one of `later`.
///
/// SQLite looks a name of an `ON` up in the whole `FROM` of its select, the tables after the join
/// among them, and only then in the queries around; a subquery in the `ON` reads its free names
/// the same way. Of an inner join it then takes the condition as one over the whole `FROM`, as a
/// conjunct of `WHERE` is (`a JOIN b ON b.k = c.z JOIN c ON 1` runs), and of a `LEFT JOIN` it
/// rejects it ("ON clause references tables to its right"). A bare name that a table before the
/// join has too is "ambiguous" to it. The lowering reads an `ON` over the tables up to its join
/// and the queries around ([`Scope::prefix`]), as PostgreSQL does, so it would read such a name
/// as a column of a query around where one has it: another column than SQLite reads.
///
/// So a name is refused where a table after the join answers to it: a qualified one by its
/// qualifier, a bare one by a column. Every name in the `ON` is looked at, those of its
/// subqueries among them, though a subquery may have a table of its own that the name is read
/// off first: that refuses more than it must. A column that a later derived table computes with
/// no alias has a name to SQLite, the text it was written as, so a name that may be such a text
/// is refused where a later table has such a column (`Scope::no_text_name` says which names).
fn sqlite_on_names_no_later_table(on: &Expr, later: &[Binding]) -> Result<()> {
    let column = |name: &str| later.iter().any(|b| b.cols.iter().any(|(c, _)| c == name));
    let text_named = later.iter().any(|b| b.cols.iter().any(|(c, _)| c == crate::mysql::NO_NAME || is_unnamed(c)));
    let found = visit_expressions(on, |e| {
        let named = match e {
            Expr::Identifier(id) => {
                let name = fold_name(id);
                (column(&name) || (text_named && crate::scope::spells_a_text(&name))).then_some(name)
            }
            Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
                let table = fold_name(&parts[parts.len() - 2]);
                later.iter().any(|b| b.alias == table).then(|| parts.iter().map(fold_name).collect::<Vec<_>>().join("."))
            }
            _ => None,
        };
        match named {
            Some(name) => ControlFlow::Break(name),
            None => ControlFlow::Continue(()),
        }
    });
    match found {
        ControlFlow::Break(name) => Err(unsupported(format!(
            "in the SQLite dialect, an ON that names {name}, which a table after its join answers to: SQLite looks              the name up in the whole FROM, and the ON is read over the tables up to its join"
        ))),
        ControlFlow::Continue(()) => Ok(()),
    }
}

/// One FROM factor, lowered.
///
/// A parenthesized join is lowered on its own, as [`join_tree_factor`] describes. The parentheses
/// cannot simply be dropped: `a LEFT JOIN (b JOIN c ON p) ON q` is not
/// `(a LEFT JOIN b ON q) JOIN c ON p`.
fn from_factor(cat: &Catalog, fns: &Fns, tf: &TableFactor, offset: usize, outer: &[Binding]) -> Result<Factor> {
    let TableFactor::NestedJoin { table_with_joins, alias } = tf else {
        let (b, rel) = factor_instance(cat, fns, tf, offset, outer)?;
        let (merged, retyped, coalesced) = (Vec::new(), Vec::new(), Vec::new());
        return Ok(Factor { binds: vec![b], rel, merged, merged_outer: false, retyped, coalesced });
    };
    // `(b JOIN c) AS x` hides `b` and `c` behind one name, over a row that may carry system
    // columns and repeat a name; that is not modelled.
    if alias.is_some() {
        return Err(unsupported("parenthesized join with an alias"));
    }
    join_tree_factor(cat, fns, table_with_joins, offset, outer)
}

/// A single FROM relation factor -> (binding with output columns, leaf relation Value).
fn factor_instance(cat: &Catalog, fns: &Fns, tf: &TableFactor, offset: usize, outer: &[Binding]) -> Result<(Binding, Value)> {
    match tf {
        TableFactor::Table {
            name,
            alias,
            args,
            version,
            with_ordinality,
            partitions,
            json_path,
            sample,
            with_hints: _,
            index_directives: _,
            inheritance,
        } => {
            // SOUNDNESS GUARDS: each of these changes which rows the factor yields, and matching on
            // the fields explicitly (rather than `..`) is what keeps a parser upgrade from adding a
            // new one that we then silently drop.
            //   args           a table-valued function, not this catalog table
            //   version        time travel — a different snapshot of the table
            //   with_ordinality  adds a row-number column, so the shape differs
            //   partitions     restricts to some partitions, so rows are missing
            //   json_path      navigates into the value rather than scanning it
            //   sample         TABLESAMPLE, which is not even deterministic
            //   inheritance    `ONLY t` reads no child table. The crate root's `read_inheritance_markers`
            //                  has dropped each marker it reads as the bare name and refused the
            //                  rest, so one that is still here was read by nothing
            let modifier = if args.is_some() {
                Some("table-valued function arguments")
            } else if version.is_some() {
                Some("FOR SYSTEM_TIME / version qualifier")
            } else if *with_ordinality {
                Some("WITH ORDINALITY")
            } else if !partitions.is_empty() {
                Some("PARTITION (...)")
            } else if json_path.is_some() {
                Some("PartiQL JSON path")
            } else if sample.is_some() {
                Some("TABLESAMPLE")
            } else if inheritance.is_some() {
                Some("ONLY / * (table inheritance)")
            } else {
                None
            };
            if let Some(m) = modifier {
                return Err(unsupported(format!("table factor with {m}")));
            }
            let tn = obj_name(name);
            // SOUNDNESS GUARD (#202): a bare `pg_*` name reads `pg_catalog`'s relation, which Postgres
            // searches before the search path, and a name under a system schema reads that schema's.
            // Neither reads the table the DDL declares, so its columns and keys say nothing about the
            // rows read: `SELECT DISTINCT attname FROM pg_attribute` is not made redundant by a
            // declared `pg_attribute (attname PRIMARY KEY)`. Before the lookup, so the refusal is the
            // same whether the DDL declares the name or not.
            if crate::normalize::system_relation(name) {
                return Err(unsupported(format!(
                    "{tn} names a system relation, which Postgres reads in place of any table the DDL declares"
                )));
            }
            // By path, each part folded as Postgres folds it: `"S".t` is not a declared `s.t`, nor
            // `"T"` a declared `t`. Postgres reads another relation by each.
            let unknown = || {
                schema(format!("unknown table {}{}", crate::catalog::display_name(name), same_last_name(cat, name)))
            };
            let idx = cat.find_name(name).ok_or_else(unknown)?;
            // An alias's column list renames the table's columns in order, and may stop short:
            // `t AS x(p, q)` makes `x.p` the first column. Resolving by the declared names instead
            // would read `x.a` in `t AS x(b, a)` as the table's own `a`.
            let mut cols = cat.tables[idx].cols.clone();
            if let Some(a) = alias.as_ref().filter(|a| !a.columns.is_empty()) {
                if a.columns.iter().any(|c| c.data_type.is_some()) {
                    return Err(unsupported("column definition list on a table"));
                }
                if a.columns.len() > cat.tables[idx].n_declared {
                    return Err(schema(format!("table {tn} has fewer columns than its alias names")));
                }
                for (col, c) in cols.iter_mut().zip(&a.columns) {
                    col.0 = fold_name(&c.name);
                }
                // Up to case, as `Catalog::check_case_collisions` compares a table's own columns.
                // Postgres accepts such an alias; only a reference to the shared name is ambiguous.
                let declared = &cols[..cat.tables[idx].n_declared];
                let same = |m: &str, n: &str| m.to_lowercase() == n.to_lowercase();
                if declared.iter().enumerate().any(|(i, (n, _))| declared[..i].iter().any(|(m, _)| same(m, n))) {
                    return Err(unsupported(format!("table alias leaves two columns of {tn} with one name")));
                }
            }
            // The name a qualified reference finds this instance by: its alias, which hides the
            // table's own name, or that name as the query spells it. Folded as Postgres folds both.
            let alias = alias.as_ref().map(|a| fold_name(&a.name)).unwrap_or_else(|| last_name(name));
            Ok((
                Binding {
                    alias,
                    cols,
                    offset,
                    table: Some(idx),
                    n_declared: cat.tables[idx].n_declared,
                },
                json!({ "scan": idx }),
            ))
        }
        TableFactor::Derived { subquery, alias, lateral, sample } => {
            // TABLESAMPLE is not deterministic, so it cannot be modelled at all.
            if sample.is_some() {
                return Err(unsupported("derived table with TABLESAMPLE"));
            }
            // A derived table is lowered against the enclosing context only, never its FROM
            // siblings -- which is exactly right for the non-lateral form. A `LATERAL` one *may*
            // see its siblings, and while a reference to one would usually just fail to resolve
            // here, it would not if a sibling shared an alias with an enclosing binding: SQL
            // resolves that to the sibling and we would silently reach the outer one instead.
            if *lateral {
                return Err(unsupported("LATERAL derived table"));
            }
            let (rel, out_cols) = lower_query_ctx(cat, fns, subquery, outer)?;
            // Postgres 16 and later accept a derived table with no alias: no qualifier can name it,
            // so it is bound under a name nothing spells ([`nameless`]) and read by bare column.
            let (name, list): (String, Vec<&sqlparser::ast::Ident>) = match alias {
                Some(a) => (fold_name(&a.name), a.columns.iter().map(|c| &c.name).collect()),
                None => (nameless(), Vec::new()),
            };
            // Output names are already folded as Postgres folds them (see [`fold_name`]), which is
            // the form a reference into the binding is looked up in ([`Scope::try_resolve`]).
            let mut cols: OutCols = out_cols;
            // A longer list is an error in Postgres. A shorter one renames the first columns in
            // order and keeps the rest, as it does for a base table.
            if list.len() > cols.len() {
                return Err(schema("derived table has fewer columns than its alias names"));
            }
            for (col, c) in cols.iter_mut().zip(list) {
                col.0 = fold_name(c);
            }
            // Two columns that share a name up to case are refused, as `Catalog::check_case_collisions`
            // refuses them in a table. A reference now tells `"b"` from `"B"`, so this is no longer
            // what keeps them apart; it stays because lifting it is a completeness change of its own.
            let low = |n: &str| n.to_lowercase();
            if let Some(i) = (1..cols.len()).find(|&i| cols[..i].iter().any(|(m, _)| low(m) == low(&cols[i].0))) {
                let name = if is_unnamed(&cols[i].0) { "?column?".to_string() } else { low(&cols[i].0) };
                return Err(unsupported(format!("derived table with two columns named {name} up to case")));
            }
            // No `table`: a derived table has no declared keys, so nothing it outputs can be shown
            // functionally dependent on a GROUP BY key.
            // A derived table's columns are its output, so all of them are visible.
            let n_declared = cols.len();
            Ok((
                Binding { alias: name, cols, offset, table: None, n_declared },
                rel,
            ))
        }
        // A call over closed arrays is a relation by now (`unnest::rows`). What is left names a
        // column, or is an array in a spelling that pass does not read, or is in a pair that pass
        // is not run on: another dialect's, or one lowered against no declared catalog.
        TableFactor::UNNEST { .. } => Err(unsupported(
            "unnest in a FROM, which is read only over parameters cast to arrays of a predefined type or over \
             ARRAY[..] of constants, in Postgres and against a declared catalog",
        )),
        other => Err(unsupported(format!("FROM factor {other:?}"))),
    }
}

/// How a join restricts its two sides.
enum JoinCond<'a> {
    On(&'a Expr),
    /// `CROSS JOIN` / `ON TRUE`: no restriction, just the product.
    Always,
    /// `USING (c, ...)`: an equality per named column, plus a column merge (see [`Scope::merged`]).
    Using(Vec<String>),
}

fn join_op(op: &JoinOperator) -> Result<(&'static str, JoinCond<'_>)> {
    use JoinOperator::*;
    let (kind, c) = match op {
        // `JOIN`/`INNER JOIN`, `LEFT [OUTER]`, `RIGHT [OUTER]`, `FULL OUTER`.
        Join(c) | Inner(c) => ("INNER", c),
        Left(c) | LeftOuter(c) => ("LEFT", c),
        Right(c) | RightOuter(c) => ("RIGHT", c),
        FullOuter(c) => ("FULL", c),
        // A cross join carries `JoinConstraint::None`, which the constraint match below turns
        // into the unrestricted product -- exactly what a cross join is.
        CrossJoin(c) => ("INNER", c),
        other => return Err(unsupported(format!("join operator {other:?}"))),
    };
    match c {
        JoinConstraint::On(e) => Ok((kind, JoinCond::On(e))),
        JoinConstraint::None => Ok((kind, JoinCond::Always)),
        JoinConstraint::Using(names) => {
            let cols = names.iter().map(last_name).collect();
            Ok((kind, JoinCond::Using(cols)))
        }
        other => Err(unsupported(format!("join constraint {other:?}"))),
    }
}

/// The `ON` equalities a `USING (c, ...)` stands for: `left.c = right.c` for each name, where
/// `left` is everything joined so far in this join tree and `right` is the factor being joined in
/// (several bindings, for a parenthesized join). Each side comes with the names `USING` merged
/// inside it.
///
/// Postgres requires the name to be present on each side exactly once, and raises "common column
/// name … appears more than once" otherwise: `a JOIN b ON TRUE JOIN c USING (x)` with `x` in `a`
/// and in `b` has no one left column to compare. A side's copies of a name are its bindings'
/// columns of that name less one for each `USING` inside it that merged two of them into one, so
/// `a JOIN b USING (x) JOIN c USING (x)` has one `x` on the left. When there is one, the first
/// binding that has the name holds its value: the merge of an inner join equals both sides, and
/// a `LEFT` join's is its left side's (a `RIGHT` or `FULL` join's coalesce is refused by the caller).
///
/// Also the names whose two sides may not be one value of one type ([`same_merged_type`]), which
/// the caller records in [`Scope::retyped`] (#385).
fn using_condition(
    cat: &Catalog,
    (left, left_merged): (&[Binding], &[String]),
    (right, right_merged): (&[Binding], &[String]),
    cols: &[String],
) -> Result<(Value, Vec<String>)> {
    let mut terms: Vec<Value> = Vec::new();
    let mut two_types: Vec<String> = Vec::new();
    for c in cols {
        let find = |bs: &[Binding], merged: &[String], side: &str| -> Result<(usize, String, Option<String>)> {
            let present: usize = bs.iter().map(|b| b.cols.iter().filter(|(n, _)| n == c).count()).sum();
            let copies = present.saturating_sub(merged.iter().filter(|m| *m == c).count());
            if copies > 1 {
                return Err(schema(format!("common USING column {c} appears more than once on the {side}")));
            }
            bs.iter()
                .find_map(|b| {
                    b.cols.iter().position(|(n, _)| n == c).map(|i| {
                        // The declared type of a base table's column; none for a derived one's.
                        let declared = b.table.and_then(|t| cat.tables.get(t)).and_then(|t| t.declared_types.get(i)).cloned();
                        (b.offset + i, b.cols[i].1.clone(), declared)
                    })
                })
                .ok_or_else(|| schema(format!("USING column {c} not on the {side}")))
        };
        let (li, lt, ld) = find(left, left_merged, "left")?;
        let (ri, rt, rd) = find(right, right_merged, "right")?;
        if !same_merged_type((&lt, ld.as_deref()), (&rt, rd.as_deref())) {
            two_types.push(c.clone());
        }
        terms.push(make_cmp("=", json!({ "column": li, "type": lt }), json!({ "column": ri, "type": rt })));
    }
    let cond = match terms.len() {
        0 => json!({ "operator": "TRUE", "operand": [], "type": "BOOLEAN" }),
        1 => terms.pop().unwrap(),
        _ => json!({ "operator": "AND", "operand": terms, "type": "BOOLEAN" }),
    };
    Ok((cond, two_types))
}

/// Whether the two sides of a `USING` column, each its frontend type and its declared type text
/// (none for a derived table's column), are one value of one type, so that the merged column,
/// read as the left side's, is what Postgres gives (#385). Postgres gives the merged column the
/// two sides' common type: over an `integer` and a `numeric` it is a `numeric`, and `k / 2` is a
/// numeric division. So the two must have one frontend type, and either one declared type, as
/// the DDL spells it, or a type whose `=` holds only between identical values (`INTEGER`,
/// `BOOLEAN`, `DATE`). Not `REAL`, where `numeric(10,2)` and `numeric` are equal and print
/// differently, nor `VARCHAR`, where a padded `char(n)` equals its trimmed text.
fn same_merged_type((lt, ld): (&str, Option<&str>), (rt, rd): (&str, Option<&str>)) -> bool {
    let spelled = |d: &str| d.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    let one_declared = matches!((ld, rd), (Some(a), Some(b)) if spelled(a) == spelled(b));
    lt == rt && (one_declared || matches!(lt, "INTEGER" | "BOOLEAN" | "DATE"))
}

fn is_pure_wildcard(s: &Select) -> bool {
    s.projection.len() == 1 && matches!(s.projection[0], SelectItem::Wildcard(_))
}

/// Expand a (non-aggregate) projection to `(output name, lowered Value)` pairs, expanding `*` and
/// `t.*` to explicit column references.
fn expand_projection(cat: &Catalog, scope: &Scope, fns: &Fns, s: &Select) -> Result<Vec<(String, Value)>> {
    let mut out: Vec<(String, Value)> = Vec::new();
    for (idx, item) in s.projection.iter().enumerate() {
        match item {
            SelectItem::UnnamedExpr(e) => out.push((expr_name(e, idx), lower_expr(cat, scope, fns, e)?)),
            SelectItem::ExprWithAlias { expr, alias } => {
                out.push((fold_name(alias), lower_expr(cat, scope, fns, expr)?))
            }
            SelectItem::Wildcard(_) => {
                // `USING` merges each named pair into one output column, so a bare `*` here has
                // fewer columns than the same query written with `ON`. We do not model the merge,
                // so expanding `*` would silently give the two forms the same shape. A qualified
                // `t.*` is unaffected (it names one side) and stays supported.
                if !scope.merged.is_empty() {
                    return Err(unsupported("bare * over a JOIN ... USING (merged columns)"));
                }
                // `n_declared`, not `cols.len()`: a Postgres system column is readable by name
                // but `SELECT *` does not return it. See `catalog::add_system_columns`.
                for b in scope.inner() {
                    for (i, (n, t)) in b.cols[..b.n_declared].iter().enumerate() {
                        out.push((n.clone(), json!({ "column": b.offset + i, "type": t })));
                    }
                }
            }
            SelectItem::ExprWithAliases { .. } => {
                return Err(unsupported("multi-alias projection (expr AS (a, b))"))
            }
            SelectItem::QualifiedWildcard(kind, _) => {
                let name = match kind {
                    SelectItemQualifiedWildcardKind::ObjectName(n) => n,
                    SelectItemQualifiedWildcardKind::Expr(_) => {
                        return Err(unsupported("expression.* wildcard"))
                    }
                };
                let q = last_name(name);
                let mut found = false;
                for b in scope.inner() {
                    if b.alias == q {
                        found = true;
                        for (i, (n, t)) in b.cols[..b.n_declared].iter().enumerate() {
                            out.push((n.clone(), json!({ "column": b.offset + i, "type": t })));
                        }
                    }
                }
                if !found {
                    // An enclosing query's binding is a qualifier Postgres accepts here.
                    if scope.binds.iter().any(|b| b.alias == q) {
                        return Err(unsupported(format!("{q}.* over an enclosing query's binding")));
                    }
                    return Err(schema(format!("unknown qualifier {q}.*")));
                }
            }
        }
    }
    Ok(out)
}

/// The output name of the unaliased select-list item `e` at position `idx`: the name Postgres gives
/// it, or, where this frontend cannot tell what that is, an [`unnamed`] placeholder that no key or
/// reference ever matches.
///
/// Postgres names such an item with `FigureColname`: a column reference after the column, a call
/// after the function, a cast after what it casts when that is a column or a call (and after the
/// type otherwise), and an operator or a constant `?column?`. The names are not decoration. A bare
/// `ORDER BY` key is an output column when one has its name ([`resolve_order_key`]), so
/// `SELECT x::int FROM t ORDER BY x` orders by the cast, not by `t.x`.
///
/// By the time this runs the tree has been through the normalizations and the cast rules, which
/// rename some calls (`now()` is `q_op_now`, `ceiling` is `ceil`, a cast may be `qcastN(..)` or gone)
/// and drop or rewrite some type names. Only shapes those passes leave recognisable are named; any
/// other is a placeholder, and a key that could have meant it is refused.
fn expr_name(e: &Expr, idx: usize) -> String {
    implicit_name(e).unwrap_or_else(|| unnamed(idx))
}

/// For an `unknown table` refusal: the catalog's tables whose last name is `name`'s up to case, as
/// ` (the catalog has s.t)`, or nothing when it has none.
///
/// A fact, not a diagnosis. A bare `t` against a declared `s.t` (or the reverse) is two tables, and
/// the same message is reached for a bare `t` that two schemas declare and nothing declares bare.
/// Up to case, though the lookup is not, so that `"S".t` or `"T"` shows the declared `s.t` or `t`
/// it is not.
fn same_last_name(cat: &Catalog, name: &ObjectName) -> String {
    let last = name.0.last().and_then(|p| p.as_ident()).map(|id| id.value.to_lowercase());
    let same: Vec<String> = cat
        .tables
        .iter()
        .filter(|t| t.path.last().map(|p| p.to_lowercase()) == last)
        .map(|t| crate::catalog::display_path(&t.path))
        .collect();
    let path = crate::catalog::rel_path(name);
    if cat.unread.iter().any(|u| Some(u) == path.as_ref()) {
        " (declared, but its columns are not read)".to_string()
    } else if same.is_empty() {
        String::new()
    } else {
        format!(" (the catalog has {})", same.join(", "))
    }
}

/// Postgres's identity for a name: an unquoted identifier folds to lower case, a quoted one is kept
/// as written, so `A`, `a` and `"a"` are one name and `"A"` is another. The rule is
/// [`crate::dml::fold_ident`]'s; every name the scope stores or looks up goes through it.
fn fold_name(id: &sqlparser::ast::Ident) -> String {
    crate::dml::fold_ident(id)
}

/// The name a relation's last name part folds to: the name a table that has no alias is referred to
/// by, as `schema.t` is referred to as `t`. A part that is not an identifier leaves the empty string,
/// which no reference equals.
fn last_name(n: &sqlparser::ast::ObjectName) -> String {
    n.0.last().and_then(|p| p.as_ident()).map(fold_name).unwrap_or_default()
}

/// [`expr_name`]'s `FigureColname`, for the shapes it can still read; `None` for the rest.
fn implicit_name(e: &Expr) -> Option<String> {
    use BinaryOperator::*;
    const OPERATOR: &str = "?column?";
    match e {
        Expr::Nested(x) => implicit_name(x),
        Expr::Value(v) => matches!(
            v.value,
            SqlValue::Number(..) | SqlValue::SingleQuotedString(_) | SqlValue::Boolean(_) | SqlValue::Null
        )
        .then(|| OPERATOR.to_string()),
        // `OVERLAPS` is a call to `overlaps` in Postgres's grammar, so it is not in this list.
        Expr::BinaryOp {
            op: Plus | Minus | Multiply | Divide | Modulo | StringConcat | Gt | Lt | GtEq | LtEq | Eq | NotEq | And | Or,
            ..
        }
        | Expr::UnaryOp { op: UnaryOperator::Not | UnaryOperator::Minus | UnaryOperator::Plus, .. }
        | Expr::IsNull(_)
        | Expr::IsNotNull(_)
        | Expr::IsTrue(_)
        | Expr::IsNotTrue(_)
        | Expr::IsFalse(_)
        | Expr::IsNotFalse(_)
        | Expr::IsUnknown(_)
        | Expr::IsNotUnknown(_)
        | Expr::IsDistinctFrom(..)
        | Expr::IsNotDistinctFrom(..)
        | Expr::Between { .. }
        | Expr::Like { .. }
        | Expr::ILike { .. }
        | Expr::In { target: InTarget::List(_) | InTarget::Subquery(_), .. }
        | Expr::AnyOp { .. }
        | Expr::AllOp { .. } => Some(OPERATOR.to_string()),
        _ => call_or_column_name(e),
    }
}

/// The name of a column reference or a call — what Postgres calls a strong name, the kind a cast
/// passes through. A cast over anything else is named after its type, which the cast rules may have
/// rewritten, so it has no name here.
fn call_or_column_name(e: &Expr) -> Option<String> {
    use sqlparser::ast::CastKind;
    match e {
        Expr::Nested(x) => call_or_column_name(x),
        Expr::Identifier(id) => Some(fold_name(id)),
        Expr::CompoundIdentifier(p) => p.last().map(fold_name),
        Expr::Cast { kind: CastKind::Cast | CastKind::DoubleColon, expr, .. } => call_or_column_name(expr),
        Expr::Function(f) => {
            let [.., last] = &f.name.0[..] else { return None };
            let name = fold_name(last.as_ident()?);
            // The typed NULL of a grouping column a grouping set leaves out ([`NULL_OF`]): named as
            // the column is, like the NULL that stands in it.
            if name == NULL_OF {
                return null_of_arg(f).and_then(call_or_column_name);
            }
            // Cast rule 5b's wrapper (`casts.rs`): the cast it stands for, over its one operand.
            if name.strip_prefix("qcast").is_some_and(|n| n.parse::<u32>().is_ok()) {
                let FunctionArguments::List(l) = &f.args else { return None };
                return match &l.args[..] {
                    [FunctionArg::Unnamed(FunctionArgExpr::Expr(x))] => call_or_column_name(x),
                    _ => None,
                };
            }
            // Symbols the normalizations and the parameter substitution introduce, which do not
            // say what the query called; and `ceil`, which may have been written `ceiling`.
            let invented = name.starts_with("q_")
                || name.strip_prefix("qp").is_some_and(|n| n.parse::<u32>().is_ok())
                || name == "ceil";
            (!invented).then_some(name)
        }
        _ => None,
    }
}

/// Whether `f` is a call of one of `names` written as the grammar's own keyword: one unquoted name
/// part, in any case. A quoted `"rollup"(a)`, or `s.rollup(a)`, is a function of the schema, not the
/// construct, so it is read as the call it is.
fn is_unquoted_call(f: &Function, names: &[&str]) -> bool {
    match &f.name.0[..] {
        [sqlparser::ast::ObjectNamePart::Identifier(id)] => {
            id.quote_style.is_none() && names.iter().any(|n| id.value.eq_ignore_ascii_case(n))
        }
        _ => false,
    }
}

/// A `GROUP BY` item that is one of the grammar's grouping constructs, as the parser read it.
fn is_grouping_construct(e: &Expr) -> bool {
    matches!(e, Expr::GroupingSets(_) | Expr::Rollup(_) | Expr::Cube(_))
}

/// A grouping construct nested in another. sqlparser reads the inner `ROLLUP(..)` of
/// `GROUPING SETS (ROLLUP(a, b), c)` as a call, so the call counts when it is one unquoted name.
fn is_nested_construct(e: &Expr) -> bool {
    is_grouping_construct(e) || matches!(e, Expr::Function(f) if is_unquoted_call(f, &["rollup", "cube"]))
}

/// Whether [`expand_grouping_sets`] has anything to do to `s`: a grouping construct in its `GROUP BY`,
/// or a plain `GROUP BY` that reads `GROUPING(..)`, which is its one grouping set.
fn needs_grouping_expansion(s: &Select) -> bool {
    let GroupByExpr::Expressions(items, _) = &s.group_by else { return false };
    items.iter().any(is_grouping_construct) || (!items.is_empty() && reads_grouping(s))
}

/// `GROUP BY` with `GROUPING SETS`, `ROLLUP` or `CUBE`, written as the union of one plain `GROUP BY`
/// per grouping set, which is what SQL defines them as: each grouping set groups the rows by its own
/// columns, the grouping columns it leaves out are NULL in its rows, and `GROUPING(a, ..)` is the bit
/// mask of the arguments it leaves out (the last argument the lowest bit). Outside the aggregates
/// only: an aggregate's arguments read the input rows, where every column has its value. `None`
/// when the `GROUP BY` has no grouping sets.
///
/// SOUNDNESS GUARDS, each a way the expansion gave, or could give, rows Postgres does not:
///
/// * The empty grouping set is `GROUP BY ()`: one group of all the rows, and so exactly one row,
///   of an empty table too. Written as an empty `GROUP BY`, it was a plain `SELECT` wherever no
///   aggregate made the branch group, one row per input row.
/// * `DISTINCT` is over the whole result. With several sets the branches carry none and are joined
///   by `UNION` instead of `UNION ALL`; with one set the lone branch keeps it. Dropped from a lone
///   branch, nothing restored it. `DISTINCT ON` is refused.
/// * A grouping column the set leaves out is NULL *of its type* ([`NULL_OF`], lowered through
///   [`typed_null`]), for every type: a bare NULL is an INTEGER, and `COALESCE(NULL, 1) / 2` divides
///   integers where `COALESCE(a, 1) / 2` over a `numeric` `a` does not, and a NULL taken for untyped
///   lets a string literal beside it decide the type of its call.
/// * The grouping expressions are matched from the top of each expression down, so that in a set
///   keeping `a / 10` and not `a` the whole `a / 10` is kept before the `a` inside it could be
///   nulled.
/// * An expression is a grouping expression when it *lowers* to the value one lowers to, in the
///   `FROM` scope, as `GROUP BY` and `ORDER BY` keys are matched, not when it is spelled like one:
///   `a` and `t.a` are one column, and `s = 'A'` and `s = 'a'` are two expressions. Two spellings
///   that lower alike are told apart where Postgres might (`NOT a = 1` and `a <> 1`), so the match is
///   refused unless both are bare column references. A grouping expression that reads no column of
///   the query's own tables (a constant, an output alias of one, an enclosing query's column) is
///   refused: a branch's `GROUP BY` would not group by it, where the select list's copy of it is
///   never recognized.
/// * A subquery in the select list or `HAVING` is refused, since the match has no scope inside it; so
///   is a wildcard, which names columns the match does not see.
/// * Only the grammar's own constructs are one: a quoted `"rollup"(a)` is a call of a function, and
///   a `ROLLUP`, `CUBE` or `GROUPING SETS` nested in another is refused. So is a `GROUPING` that
///   no branch can rewrite (inside an aggregate, which Postgres rejects), which would be expanded
///   again without end.
/// * `GROUPING` over more than 31 arguments, or over one that is not a grouping expression, is what
///   Postgres rejects, and is refused as such.
/// * The placeholders this writes are reserved names ([`RESERVED_PREFIX`]), which no input spells,
///   so no column of the input can be taken for one.
fn expand_grouping_sets(cat: &Catalog, fns: &Fns, s: &Select, outer: &[Binding]) -> Result<Option<SetExpr>> {
    if !needs_grouping_expansion(s) {
        return Ok(None);
    }
    let GroupByExpr::Expressions(items, modifiers) = &s.group_by else { return Ok(None) };
    if !modifiers.is_empty() {
        return Err(unsupported("GROUP BY modifiers beside grouping sets"));
    }
    if s.from.is_empty() {
        return Err(unsupported("grouping sets without a FROM clause"));
    }
    let distinct = match &s.distinct {
        None | Some(Distinct::All) => false,
        Some(Distinct::Distinct) => true,
        Some(Distinct::On(_)) => return Err(unsupported("DISTINCT ON beside grouping sets")),
    };
    let exprs: Vec<&Expr> = s
        .projection
        .iter()
        .map(|it| item_expr(it).ok_or_else(|| unsupported("a wildcard beside grouping sets")))
        .collect::<Result<_>>()?;
    if exprs.iter().copied().chain(s.having.as_ref()).any(crate::normalize::contains_subquery) {
        return Err(unsupported("a subquery in the select list or HAVING beside grouping sets"));
    }
    // the grouping sets: one alternative of every item, all combinations
    let nested = |lists: &[Vec<Expr>]| lists.iter().flatten().any(is_nested_construct);
    let mut sets: Vec<Vec<Expr>> = vec![Vec::new()];
    for item in items {
        let alternatives: Vec<Vec<Expr>> = match item {
            Expr::GroupingSets(gs) if nested(gs) => {
                return Err(unsupported("a ROLLUP, CUBE or GROUPING SETS nested in GROUPING SETS"))
            }
            Expr::Rollup(r) | Expr::Cube(r) if nested(r) => {
                return Err(unsupported("a grouping set nested in ROLLUP or CUBE"))
            }
            Expr::GroupingSets(gs) => gs.clone(),
            Expr::Rollup(r) => (0..=r.len()).rev().map(|k| r[..k].concat()).collect(),
            Expr::Cube(c) => {
                if c.len() > 6 {
                    return Err(unsupported("CUBE over more than six columns"));
                }
                (0..(1u32 << c.len()))
                    .rev()
                    .map(|mask| {
                        (0..c.len()).filter(|i| mask & (1 << (c.len() - 1 - i)) != 0).flat_map(|i| c[i].clone()).collect()
                    })
                    .collect()
            }
            Expr::Tuple(t) => vec![t.clone()],
            other => vec![vec![other.clone()]],
        };
        sets = sets
            .iter()
            .flat_map(|prefix| {
                alternatives.iter().map(move |a| {
                    let mut v = prefix.clone();
                    v.extend(a.iter().cloned());
                    v
                })
            })
            .collect();
    }
    // Each grouping expression lowered in the FROM scope, as the branches' own `GROUP BY` will read
    // it: the one value every spelling of it is matched by.
    let (scope, _) = build_from_clause(cat, fns, &s.from, outer)?;
    let mut all: Vec<(Value, Expr)> = Vec::new();
    let mut set_ix: Vec<Vec<usize>> = Vec::new();
    for set in &sets {
        let mut ix = Vec::new();
        for e in set {
            let (v, _) = lower_group_key(cat, &scope, fns, s, e)?;
            if !reads_own_column(&scope, &v) {
                return Err(unsupported(
                    "a grouping expression that reads no column of the query's own tables",
                ));
            }
            let i = match all.iter().position(|(g, _)| *g == v) {
                Some(i) => {
                    require_same_spelling(&all[i].1, e)?;
                    i
                }
                None => {
                    all.push((v, e.clone()));
                    all.len() - 1
                }
            };
            ix.push(i);
        }
        set_ix.push(ix);
    }
    let mut branches: Vec<SetExpr> = Vec::new();
    for (set, ix) in sets.iter().zip(&set_ix) {
        let mut b = s.clone();
        b.distinct = if sets.len() == 1 { s.distinct.clone() } else { None };
        // `GROUP BY ()` for the empty set: one group, which `group_by_exprs` reads as no key
        b.group_by = GroupByExpr::Expressions(
            if set.is_empty() { vec![Expr::Tuple(Vec::new())] } else { set.clone() },
            Vec::new(),
        );
        for item in b.projection.iter_mut() {
            match item {
                SelectItem::UnnamedExpr(e) => {
                    // a column the set leaves out keeps its name: an enclosing query reads it by name
                    let name = match e {
                        Expr::Identifier(id) => Some(id.clone()),
                        Expr::CompoundIdentifier(ids) => ids.last().cloned(),
                        _ => None,
                    };
                    let before = e.clone();
                    rewrite_for_grouping_set(cat, &scope, fns, &all, ix, e)?;
                    if let (Some(alias), true) = (name, *e != before) {
                        *item = SelectItem::ExprWithAlias { expr: e.clone(), alias };
                    }
                }
                SelectItem::ExprWithAlias { expr, .. } => rewrite_for_grouping_set(cat, &scope, fns, &all, ix, expr)?,
                _ => return Err(unsupported("a wildcard beside grouping sets")),
            }
        }
        if let Some(h) = b.having.as_mut() {
            rewrite_for_grouping_set(cat, &scope, fns, &all, ix, h)?;
        }
        // Each branch is a plain `GROUP BY`. One that would be expanded again, a `GROUPING` the
        // rewrite did not reach (inside an aggregate, which Postgres rejects), would never end.
        if needs_grouping_expansion(&b) {
            return Err(schema("aggregate function calls cannot be nested (a GROUPING inside an aggregate)"));
        }
        branches.push(SetExpr::Select(Box::new(b)));
    }
    let mut it = branches.into_iter();
    let mut out = it.next().expect("one grouping set at least");
    for b in it {
        out = SetExpr::SetOperation {
            left: Box::new(out),
            op: SetOperator::Union,
            // `SELECT DISTINCT` over the union of the branches is their `UNION`
            set_quantifier: if distinct { SetQuantifier::None } else { SetQuantifier::All },
            right: Box::new(b),
        };
    }
    Ok(Some(out))
}

/// Whether the lowered `v` reads a column of the query's own tables: a level within one of the
/// scope's own bindings, as [`reads_only_enclosing_columns`] counts one.
fn reads_own_column(scope: &Scope, v: &Value) -> bool {
    let mut levels = Vec::new();
    ir_levels(v, &mut levels);
    levels.iter().any(|&l| scope.inner().iter().any(|b| l >= b.offset && l < b.offset + b.cols.len()))
}

/// Whether `e` is a column reference as written: a name, or a qualified one.
fn is_column_ref(e: &Expr) -> bool {
    match e {
        Expr::Nested(x) => is_column_ref(x),
        e => matches!(e, Expr::Identifier(_) | Expr::CompoundIdentifier(_)),
    }
}

/// `e` without the parentheses around it.
fn unparenthesized(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(x) => unparenthesized(x),
        e => e,
    }
}

/// In the MySQL dialect, whether MySQL reads the `ORDER BY` key `e` as the select item `x`, which
/// it then orders by and holds to nothing more (`find_order_in_list`).
///
/// MySQL compares the key, before it resolves a name of it, with each select item, resolved
/// (`Item::eq`): the two are to be written alike ([`mysql_spelling`]), and hold no query
/// ([`holds_query`]), and a column of the key is
/// the item's column of that name where the key names it alone, and where it names it by a table
/// that is the table the item's column is of. So `ORDER BY COUNT(id)` is the item `COUNT(s.id)`,
/// though `id` is a column of two tables of the query, and `ORDER BY t.id` is not the item `p.id`
/// (of a `SELECT DISTINCT`, ERROR 3065). A column the key names by a table and the item alone is
/// taken for no match here, which leaves the key to be read on its own.
fn mysql_order_key_is_item(x: &Expr, e: &Expr) -> bool {
    /// The table each column `e` names is named by, in turn; `None` of a column named alone.
    fn tables(e: &Expr) -> Vec<Option<Vec<String>>> {
        let mut out = Vec::new();
        let _ = visit_expressions(e, |x| {
            match x {
                Expr::Identifier(_) => out.push(None),
                Expr::CompoundIdentifier(parts) => {
                    out.push(parts.split_last().map(|(_, table)| table.iter().map(|p| p.value.clone()).collect()))
                }
                _ => {}
            }
            ControlFlow::<()>::Continue(())
        });
        out
    }
    let (item, key) = (tables(x), tables(e));
    !holds_query(e)
        && mysql_spelling(x) == mysql_spelling(e)
        && item.len() == key.len()
        && item.iter().zip(&key).all(|(i, k)| k.is_none() || i == k)
}

/// In the MySQL dialect, refuse a `GROUP BY` key, or a key of an `ORDER BY` that takes a slice, `e`
/// of the select `s` over `scope`, that MySQL may read as a select item of another value.
///
/// MySQL compares such a key, before it resolves a name of it, with the select items, and groups or
/// sorts by the first it takes the key for (`find_order_in_list`, `Item::eq`). The lowering reads the
/// key by its own value. The two part where `Item::eq` takes the key for an item of another value: a
/// column the key names alone and the item by another table (`ORDER BY x + y` is the item `o.x +
/// u.y`, of a query around, and sorts by `o.x`), and a simple `CASE` and a searched one of one list
/// of arguments (`GROUP BY x, CASE a WHEN b THEN c END` groups by `x` twice where `x` is `CASE WHEN
/// b THEN c ELSE a END`), which the reader refuses first, as the tree here is the one it rewrote
/// (`mysql::case_forms`). So each item MySQL takes the key for ([`mysql_order_key_is_item`]: written
/// alike, and of the table the key names a column by, where it names one) and not written as it is
/// to lower to the key's value; one that does not, or that cannot be lowered here, is refused. An
/// item written as the key is the key, and `GROUP BY s.id` beside the item `p.id` is no match.
fn mysql_key_items_agree(cat: &Catalog, scope: &Scope, fns: &Fns, s: &Select, e: &Expr) -> Result<()> {
    use crate::casts::unwrap_nested;

    if holds_query(e) {
        return Ok(());
    }
    let others: Vec<&Expr> = s
        .projection
        .iter()
        .filter_map(item_expr)
        .filter(|x| unwrap_nested(x) != unwrap_nested(e) && mysql_order_key_is_item(x, e))
        .collect();
    if others.is_empty() {
        return Ok(());
    }
    let refuse = || {
        unsupported(format!(
            "in the MySQL dialect, the key {e}, which MySQL may read as a select item spelled as it of another \
             value: it compares the key with the select items before it reads a name of it"
        ))
    };
    let key = lower_expr(cat, scope, fns, e).map_err(|_| refuse())?;
    for x in others {
        if lower_expr(cat, scope, fns, x).map_err(|_| refuse())? != key {
            return Err(refuse());
        }
    }
    Ok(())
}

/// In the MySQL dialect, refuse a key of `q`'s `ORDER BY`, which takes a slice, that MySQL may sort
/// by a select item of another value ([`mysql_key_items_agree`]). An output column, a position or a
/// name the select list gives, is that column to both.
fn mysql_sliced_order_items(
    cat: &Catalog,
    fns: &Fns,
    q: &Query,
    out_cols: &OutCols,
    sortable: Option<&SortScope>,
) -> Result<()> {
    use sqlparser::ast::OrderByKind;

    let (Some(order_by), Some(SortScope { scope, .. }), SetExpr::Select(s)) = (&q.order_by, sortable, q.body.as_ref())
    else {
        return Ok(());
    };
    let OrderByKind::Expressions(keys) = &order_by.kind else { return Ok(()) };
    for key in keys {
        if let OrderKey::Input(e) = resolve_order_key(&key.expr, out_cols, "ORDER BY")? {
            mysql_key_items_agree(cat, scope, fns, s, e)?;
        }
    }
    Ok(())
}

/// SOUNDNESS GUARD: two expressions that lower to one value are taken to be one grouping expression,
/// as Postgres takes two that are `equal()`. The lowering can identify two that Postgres tells apart
/// (`NOT a = 1` and `a <> 1` lower alike), so they are the same only when written alike, parentheses
/// aside, or when both are column references, which Postgres resolves to one variable however they
/// are qualified.
fn same_grouping_expression(a: &Expr, b: &Expr) -> bool {
    (is_column_ref(a) && is_column_ref(b)) || unparenthesized(a).to_string() == unparenthesized(b).to_string()
}

/// In the MySQL dialect, `e` as MySQL tells it from another expression where it matches one with
/// the other: a select item or `HAVING` with a `GROUP BY` key, an `ORDER BY` key with a key or a
/// select item of a grouped select, and with a select item of a `SELECT DISTINCT` (MySQL's
/// `Item::eq`). MySQL matches them as written, and rejects the query where they are written apart
/// (ERROR 1055, 3065), where the lowering matched two that lower to one value: `d = '2019-01-05'`
/// and `d = DATE '2019-01-05'`, `n BETWEEN 1 AND 2` and `n >= 1 AND n <= 2`, `DATEDIFF(dt, x)` and
/// `DATEDIFF(DATE(dt), x)`. So a match is taken in this dialect only where the two spellings are
/// one as well.
///
/// The spelling is the tree of `e`, compared as a tree (`==`, which reads no place in the text),
/// without parentheses, with a column by its name alone and every name in lower case, and with a
/// chain of `AND` or of `OR` as one chain, as MySQL matches them: on the reference server
/// `DATEDIFF(t.d, x)` is `datediff(d, x)` there, and `(a AND b) AND c` is `a AND (b AND c)`; but
/// `a - (b - c)` is not `a - b - c`, nor `a + (b + c)` `a + b + c`, which the text without its
/// parentheses would make one; and with a `CASE` as the list of its arguments MySQL compares, which
/// makes a simple `CASE` and a searched one alike (`CASE a WHEN b THEN c END` is `CASE WHEN b THEN
/// c ELSE a END` to MySQL, though the two differ where `a` is not `b`). And beside it, for each literal, `CASE` and
/// call, whether [`crate::mysql::read`] wrote it in another's place: what it wrote has no place in
/// the text it read (an empty span, a `CASE` without its token), so `IF(c, a, b)` is not `CASE WHEN c
/// THEN a ELSE b END` here, `IFNULL` not `COALESCE`, `TRUE` not `1`, nor the integer MySQL makes of
/// a condition the `CASE` that says it. What the reader writes alike, and from words of its own,
/// it refuses where MySQL tells them apart (`mysql::Spelled`).
///
/// An expression that holds a query MySQL matches with nothing written alike ([`holds_query`]).
pub(crate) fn mysql_spelling(e: &Expr) -> (Expr, Vec<bool>) {
    use sqlparser::ast::{visit_expressions_mut, ObjectNamePart};
    use sqlparser::tokenizer::{Span, Token};

    let mut written = Vec::new();
    let _ = visit_expressions(e, |x| {
        let mark = match x {
            Expr::Value(v) => Some(v.span != Span::empty()),
            Expr::TypedString(t) => Some(t.value.span != Span::empty()),
            Expr::Case { case_token, .. } => Some(case_token.0.token != Token::EOF),
            Expr::Function(f) => Some(f.name.0.iter().all(|p| p.as_ident().is_none_or(|id| id.span != Span::empty()))),
            _ => None,
        };
        written.extend(mark);
        ControlFlow::<()>::Continue(())
    });
    let mut e = e.clone();
    let _ = visit_expressions_mut(&mut e, |x| {
        while let Expr::Nested(inner) = x {
            *x = std::mem::replace(&mut **inner, Expr::Value(SqlValue::Null.into()));
        }
        if let Expr::CompoundIdentifier(parts) = x {
            if let Some(last) = parts.pop() {
                *x = Expr::Identifier(last);
            }
        }
        let lower = |id: &mut sqlparser::ast::Ident| {
            id.value.make_ascii_lowercase();
            id.quote_style = None;
        };
        match x {
            Expr::Identifier(id) => lower(id),
            Expr::Function(f) => f.name.0.iter_mut().for_each(|p| {
                if let ObjectNamePart::Identifier(id) = p {
                    lower(id);
                }
            }),
            _ => {}
        }
        // MySQL's `CASE` is one call over the `WHEN` and `THEN` of each branch, then the operand of
        // a simple `CASE`, then the `ELSE`, and `Item::eq` compares those alone: on the reference
        // server `CASE a WHEN b THEN c END` is `CASE WHEN b THEN c ELSE a END`, and `CASE a WHEN b
        // THEN c ELSE d END` is `CASE WHEN b THEN c WHEN a THEN d END`. A row, which the reader
        // refuses, holds the arguments here, after a mark no query can write.
        if let Expr::Case { operand, conditions, else_result, .. } = x {
            let mut args = vec![Expr::Value(SqlValue::Placeholder("CASE".into()).into())];
            for when in std::mem::take(conditions) {
                args.push(when.condition);
                args.push(when.result);
            }
            args.extend(operand.take().map(|o| *o));
            args.extend(else_result.take().map(|e| *e));
            *x = Expr::Tuple(args);
        }
        // Children first, so each operand is a chain of its own already, without parentheses.
        if let Expr::BinaryOp { op: op @ (BinaryOperator::And | BinaryOperator::Or), .. } = x {
            fn operands(e: Expr, op: &BinaryOperator, out: &mut Vec<Expr>) {
                match e {
                    Expr::BinaryOp { left, op: o, right } if o == *op => {
                        operands(*left, op, out);
                        operands(*right, op, out);
                    }
                    e => out.push(e),
                }
            }
            let op = op.clone();
            let mut parts = Vec::new();
            operands(std::mem::replace(x, Expr::Value(SqlValue::Null.into())), &op, &mut parts);
            let mut parts = parts.into_iter();
            if let Some(first) = parts.next() {
                *x = parts.fold(first, |l, r| Expr::BinaryOp { left: Box::new(l), op: op.clone(), right: Box::new(r) });
            }
        }
        ControlFlow::<()>::Continue(())
    });
    (e, written)
}

/// Whether `e` holds a query: a scalar subquery, `EXISTS`, `IN (SELECT …)`, at any depth.
///
/// MySQL matches such an expression with no other written alike: on the reference server
/// `SELECT (SELECT …) AS m … GROUP BY (SELECT …)`, the same subquery twice, is ERROR 1055, as is a
/// second select item written as the first under `GROUP BY m`, and an `ORDER BY` key written as an
/// item that holds one is read on its own, through the columns it reads. The item is its own key
/// where the `GROUP BY` names it by its position or alias, and its own `ORDER BY` key so.
pub(crate) fn holds_query(e: &Expr) -> bool {
    use sqlparser::ast::{Visit, Visitor};

    struct Find;
    impl Visitor for Find {
        type Break = ();
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            ControlFlow::Break(())
        }
    }
    e.visit(&mut Find).is_break()
}

fn require_same_spelling(a: &Expr, b: &Expr) -> Result<()> {
    if same_grouping_expression(a, b) {
        Ok(())
    } else {
        Err(unsupported(format!("grouping expressions {a} and {b}, spelled differently, that lower alike")))
    }
}

/// One select item or the `HAVING` of a grouping set's branch, rewritten for that set: each
/// aggregate as written, `GROUPING(..)` as its mask, each grouping expression the set keeps as
/// itself and each it leaves out as [`NULL_OF`] it. Top-down ([`GroupingSetRewrite`]), with a
/// placeholder standing in for whatever the walk must not descend into, put back at the end.
fn rewrite_for_grouping_set(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    all: &[(Value, Expr)],
    set: &[usize],
    e: &mut Expr,
) -> Result<()> {
    let mut pass = GroupingSetRewrite { cat, scope, fns, all, set, saved: Vec::new(), error: None };
    let _ = sqlparser::ast::VisitMut::visit(e, &mut pass);
    if let Some(err) = pass.error {
        return Err(err);
    }
    let saved = pass.saved;
    let mut unwritten = false;
    let _ = sqlparser::ast::visit_expressions_mut(e, |x: &mut Expr| {
        if let Expr::Identifier(id) = x {
            if let Some(n) = id.value.strip_prefix(PLACEHOLDER).and_then(|n| n.parse::<usize>().ok()) {
                match saved.get(n) {
                    Some(v) => *x = v.clone(),
                    None => unwritten = true,
                }
            }
        }
        ControlFlow::<()>::Continue(())
    });
    if unwritten {
        // Unreachable while `refuse_reserved_identifiers` holds; refused rather than indexed.
        return Err(unsupported("a grouping-set placeholder the rewrite did not write"));
    }
    Ok(())
}

/// The placeholders of [`rewrite_for_grouping_set`], `__sqleq_gs_N`, N an index into its `saved`.
const PLACEHOLDER: &str = "__sqleq_gs_";

/// `__sqleq_null_of(x)`: NULL, of `x`'s type. Written by [`expand_grouping_sets`] for a grouping
/// column a set leaves out, and lowered by [`lower_expr`] and [`AggCtx::lower_post`] ([`typed_null`])
/// from `x` lowered in the FROM scope, where `x` is a column whatever the branch groups by.
const NULL_OF: &str = "__sqleq_null_of";

/// The argument of a [`NULL_OF`] call, or `None` for any other call.
fn null_of_arg(f: &Function) -> Option<&Expr> {
    if !obj_name(&f.name).eq_ignore_ascii_case(NULL_OF) {
        return None;
    }
    match &f.args {
        FunctionArguments::List(l) => match &l.args[..] {
            [FunctionArg::Unnamed(FunctionArgExpr::Expr(x))] => Some(x),
            _ => None,
        },
        _ => None,
    }
}

/// [`NULL_OF`] over `x`.
fn null_of(x: Expr) -> Expr {
    use sqlparser::ast::{Ident, ObjectName, ObjectNamePart};
    Expr::Function(Function {
        name: ObjectName(vec![ObjectNamePart::Identifier(Ident::new(NULL_OF))]),
        uses_odbc_syntax: false,
        parameters: FunctionArguments::None,
        args: FunctionArguments::List(FunctionArgumentList {
            duplicate_treatment: None,
            args: vec![FunctionArg::Unnamed(FunctionArgExpr::Expr(x))],
            clauses: Vec::new(),
        }),
        filter: None,
        null_treatment: None,
        over: None,
        within_group: Vec::new(),
    })
}

/// The rewrite of one expression for one grouping set; see [`rewrite_for_grouping_set`].
struct GroupingSetRewrite<'a> {
    cat: &'a Catalog,
    /// The FROM scope, which every expression is matched in.
    scope: &'a Scope,
    fns: &'a Fns,
    /// Every grouping expression of the query, lowered in `scope`, with the spelling it first had.
    all: &'a [(Value, Expr)],
    /// The ones this set groups by, as indices into `all`.
    set: &'a [usize],
    /// What each placeholder stands for: an aggregate call as written, a grouping expression the set
    /// keeps, or the [`NULL_OF`] of one it leaves out.
    saved: Vec<Expr>,
    error: Option<crate::error::FrontendError>,
}

impl GroupingSetRewrite<'_> {
    fn placeholder(&mut self, stands_for: Expr) -> Expr {
        let n = self.saved.len();
        self.saved.push(stands_for);
        Expr::Identifier(sqlparser::ast::Ident::new(format!("{PLACEHOLDER}{n}")))
    }

    /// The grouping expression `e` is, if it lowers, in the FROM scope, to the value one lowers to.
    /// An expression that does not lower here is not one: a real error in it is the branch's to raise.
    fn grouping_index(&self, e: &Expr) -> Result<Option<usize>> {
        if contains_agg(self.fns, e) {
            return Ok(None);
        }
        let Ok(v) = lower_expr(self.cat, self.scope, self.fns, e) else { return Ok(None) };
        let Some(i) = self.all.iter().position(|(g, _)| *g == v) else { return Ok(None) };
        require_same_spelling(&self.all[i].1, e)?;
        Ok(Some(i))
    }

    /// `GROUPING(args)` for this set: the bit mask of the arguments the set leaves out.
    fn grouping_mask(&self, f: &Function) -> Result<u32> {
        let args: Vec<&Expr> = match &f.args {
            FunctionArguments::List(l) => l
                .args
                .iter()
                .filter_map(|a| match a {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let n = args.len();
        if n == 0 || n > 31 {
            return Err(schema("GROUPING must have between one and 31 arguments"));
        }
        let mut mask: u32 = 0;
        for (i, a) in args.iter().enumerate() {
            let Some(g) = self.grouping_index(a)? else {
                return Err(schema("arguments to GROUPING must be grouping expressions of the associated query level"));
            };
            if !self.set.contains(&g) {
                mask |= 1 << (n - 1 - i);
            }
        }
        Ok(mask)
    }
}

impl sqlparser::ast::VisitorMut for GroupingSetRewrite<'_> {
    type Break = ();

    /// Before anything inside the expression is looked at; what a placeholder replaces has no inside
    /// left to look at, so the walk never reaches into an aggregate's arguments or a kept grouping
    /// expression.
    fn pre_visit_expr(&mut self, x: &mut Expr) -> ControlFlow<()> {
        if self.error.is_some() {
            return ControlFlow::Break(());
        }
        // 1. aggregates aside: their arguments read the rows, not the grouping
        if is_agg_call(self.fns, x) {
            *x = self.placeholder(x.clone());
            return ControlFlow::Continue(());
        }
        // 2. GROUPING(..) as its mask, read off its arguments as written
        let mask = match &*x {
            Expr::Function(f) if is_unquoted_call(f, &["grouping"]) => Some(self.grouping_mask(f)),
            _ => None,
        };
        match mask {
            Some(Ok(mask)) => {
                *x = Expr::value(sqlparser::ast::Value::Number(mask.to_string(), false));
                return ControlFlow::Continue(());
            }
            Some(Err(e)) => {
                self.error = Some(e);
                return ControlFlow::Break(());
            }
            None => {}
        }
        // 3. a grouping expression: kept as it is, or NULL of its type where the set leaves it out
        match self.grouping_index(x) {
            Ok(Some(g)) => {
                let stands_for = if self.set.contains(&g) { x.clone() } else { null_of(x.clone()) };
                *x = self.placeholder(stands_for);
            }
            Ok(None) => {}
            Err(e) => {
                self.error = Some(e);
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }
}

/// Whether the projection or the `HAVING` of `s` calls `GROUPING(..)` as the grammar's own
/// operation, not a function of the schema that is named so.
fn reads_grouping(s: &Select) -> bool {
    let mut found = false;
    let mut look = |e: &Expr| {
        let _ = sqlparser::ast::visit_expressions(e, |x: &Expr| {
            if let Expr::Function(f) = x {
                if is_unquoted_call(f, &["grouping"]) {
                    found = true;
                }
            }
            ControlFlow::<()>::Continue(())
        });
    };
    for item in &s.projection {
        match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => look(e),
            _ => {}
        }
    }
    if let Some(h) = &s.having {
        look(h);
    }
    found
}

fn group_by_empty(s: &Select) -> bool {
    matches!(&s.group_by, GroupByExpr::Expressions(v, _) if v.is_empty())
}

/// Whether `s` is an aggregate query: its select list or its `HAVING` holds an aggregate, or it has
/// a `GROUP BY` or a `HAVING` at all. What the lowering takes to [`lower_aggregate`], and what
/// [`order_by_changes_rows`] asks before it reads an aggregate in an `ORDER BY` as one that makes
/// the query so.
fn is_aggregated(fns: &Fns, s: &Select) -> bool {
    let has_agg = s.projection.iter().any(|it| item_expr(it).is_some_and(|e| contains_agg(fns, e)))
        || s.having.as_ref().is_some_and(|h| contains_agg(fns, h));
    has_agg || !group_by_empty(s) || s.having.is_some()
}

fn group_by_exprs(s: &Select) -> Result<Vec<&Expr>> {
    match &s.group_by {
        // `GROUP BY (a, b, c)` is a row constructor, and grouping on the row is the same partition
        // as grouping on its members: grouping compares with NULLs equal, and row comparison is
        // field-wise, so two rows agree on the row value exactly when they agree on every member.
        // Flattening it is also what lets the projection reach the members — `SELECT a` matches the
        // key `a`, where against a single row-valued key it would look like a non-grouped column.
        GroupByExpr::Expressions(v, _) => Ok(v
            .iter()
            .flat_map(|e| match e {
                Expr::Tuple(items) => items.iter().collect::<Vec<_>>(),
                other => vec![other],
            })
            .collect()),
        GroupByExpr::All(_) => Err(unsupported("GROUP BY ALL")),
    }
}

fn item_expr(it: &SelectItem) -> Option<&Expr> {
    match it {
        SelectItem::UnnamedExpr(e) => Some(e),
        SelectItem::ExprWithAlias { expr, .. } => Some(expr),
        _ => None,
    }
}

struct Agg {
    op: String,
    args: Vec<Expr>,
    distinct: bool,
    /// The `FILTER (WHERE p)` predicate, evaluated per input row before the fold.
    filter: Option<Expr>,
}

/// One argument of a call, as lowering reads it.
enum CallArg<'a> {
    /// A positional expression.
    Expr(&'a Expr),
    /// A bare `*`, which only `count(*)` gives a meaning to.
    Star,
}

/// Everything call lowering reads of a [`Function`] besides its name: the arguments, whether they are
/// `DISTINCT`, and the `FILTER`. The aggregate path ([`agg_of`]) reads all three; the scalar paths
/// refuse a `DISTINCT`, a `FILTER` and a `*`, each of which says the call is an aggregate.
struct CallParts<'a> {
    args: Vec<CallArg<'a>>,
    distinct: bool,
    filter: Option<&'a Expr>,
}

/// Take a call apart into its [`CallParts`], refusing every other part it can carry.
///
/// SOUNDNESS GUARD. Each of these changes what a call computes, and none has a place in the IR:
/// a named argument (`make_interval(days => a)`, and the SQL/JSON `json_object('k' VALUE a)`, which
/// sqlparser reads as one), a `t.*` argument, `WITHIN GROUP`, an `ORDER BY`, `LIMIT`, `WHERE`,
/// `HAVING`, `SEPARATOR` or `ON OVERFLOW` inside the parentheses, the SQL/JSON `ABSENT ON NULL` and
/// `RETURNING`, `IGNORE NULLS`, a second parameter list, the ODBC `{fn ...}` form, and `OVER`. The
/// call sites used to keep the positional arguments and skip the rest, so `make_interval(days => a)`
/// and `make_interval(hours => a)` both lowered to `MAKE_INTERVAL()`: one term for two different
/// calls, which every prover then proves equal.
///
/// [`Function`] and its argument list are destructured with no `..`, so a field a parser upgrade adds
/// is a compile error here rather than one more part of a call that lowering drops.
fn call_parts(f: &Function) -> Result<CallParts<'_>> {
    let Function { name, uses_odbc_syntax, parameters, args, within_group, filter, null_treatment, over } =
        f;
    if over.is_some() {
        return Err(unsupported("window function (OVER)"));
    }
    if *uses_odbc_syntax {
        return Err(unsupported(format!("ODBC-escaped call {{fn {name}(..)}}")));
    }
    if !matches!(parameters, FunctionArguments::None) {
        return Err(unsupported(format!("second argument list on {name}")));
    }
    if !within_group.is_empty() {
        return Err(unsupported(format!("WITHIN GROUP on {name}")));
    }
    if let Some(n) = null_treatment {
        return Err(unsupported(format!("{n} on {name}")));
    }
    let filter = filter.as_deref();
    let list = match args {
        FunctionArguments::None => return Ok(CallParts { args: Vec::new(), distinct: false, filter }),
        FunctionArguments::Subquery(_) => return Err(unsupported("function with a subquery argument")),
        FunctionArguments::List(l) => l,
    };
    let FunctionArgumentList { duplicate_treatment, args, clauses } = list;
    if let Some(c) = clauses.first() {
        return Err(unsupported(format!("`{c}` in a call to {name}")));
    }
    let args = args
        .iter()
        .map(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Ok(CallArg::Expr(e)),
            FunctionArg::Unnamed(FunctionArgExpr::Wildcard) => Ok(CallArg::Star),
            other => Err(unsupported(format!("argument `{other}` in a call to {name}"))),
        })
        .collect::<Result<Vec<_>>>()?;
    let distinct = matches!(duplicate_treatment, Some(DuplicateTreatment::Distinct));
    Ok(CallParts { args, distinct, filter })
}

/// The arguments of a call on a scalar path, where a `DISTINCT`, a `FILTER` or a `*` cannot be lowered.
///
/// SOUNDNESS GUARD. Postgres accepts each of the three only on an aggregate, so a call carrying one is
/// an aggregate this frontend did not recognise, and a per-row reading of it gets the row count wrong.
/// `DISTINCT` used to be dropped here outright.
fn scalar_args<'a>(f: &'a Function, name: &str) -> Result<Vec<&'a Expr>> {
    let parts = call_parts(f)?;
    if parts.distinct || parts.filter.is_some() {
        return Err(unsupported(format!("DISTINCT or FILTER on {name}, which is not a known aggregate")));
    }
    parts
        .args
        .into_iter()
        .map(|a| match a {
            CallArg::Expr(e) => Ok(e),
            CallArg::Star => Err(unsupported(format!("`*` argument to {name}, which is not a known aggregate"))),
        })
        .collect()
}

/// Whether `e` is an aggregate function call: one of the builtins, or a name the input declared with
/// `declare aggregate function`. A windowed call (`OVER`) is not an aggregate for grouping purposes.
fn is_agg_call(fns: &Fns, e: &Expr) -> bool {
    let Expr::Function(f) = e else { return false };
    if f.over.is_some() {
        return false;
    }
    // The names we know on our own are matched on the qualified spelling only — `myschema.sum` is
    // not assumed to be `SUM` (see [`reject_qualified_builtin_agg`], which refuses that case
    // downstream). A *declared* aggregate is matched on either spelling: missing it here is the
    // dangerous direction, since the call would then take the scalar path and inflate the row count.
    let (full, bare) = fn_names(f);
    is_known_agg(&full) || fn_decl(fns, &full, &bare).is_some_and(|d| d.aggregate)
}

/// Whether `e` contains an aggregate call anywhere in *this* query's expression tree.
///
/// `SELECT COALESCE(SUM(a), 0) FROM t` is an aggregate query even though the projection item is a
/// `COALESCE`, so looking only at the top of each item would lower `SUM` as a per-row scalar and
/// silently produce one output row per input row. Recursion deliberately stops at subqueries (an
/// aggregate in there belongs to the subquery, or, when it reads only enclosing columns, is refused
/// there by [`reads_only_enclosing_columns`]) and at windowed calls (not aggregates here).
///
/// This is a *completeness* aid, not the safety net, for every aggregate [`is_agg_call`] recognises:
/// one this walk misses reaches [`lower_expr`]'s function arm, which refuses it, so that gap costs
/// coverage, never soundness. Every built-in Postgres aggregate is either recognised or refused by
/// name there (see [`OPAQUE_AGGS`]), so the guarantee covers them all. What neither can catch is an
/// aggregate a user defined and the input did not declare: to this frontend it is a name like any
/// function's, and it is lowered per row.
fn contains_agg(fns: &Fns, e: &Expr) -> bool {
    if is_agg_call(fns, e) {
        return true;
    }
    let any = |es: &[Expr]| es.iter().any(|x| contains_agg(fns, x));
    match e {
        Expr::Nested(i) | Expr::UnaryOp { expr: i, .. } | Expr::Cast { expr: i, .. } => {
            contains_agg(fns, i)
        }
        Expr::IsNull(i) | Expr::IsNotNull(i) | Expr::IsTrue(i) | Expr::IsNotTrue(i) => {
            contains_agg(fns, i)
        }
        Expr::IsFalse(i) | Expr::IsNotFalse(i) | Expr::IsUnknown(i) | Expr::IsNotUnknown(i) => {
            contains_agg(fns, i)
        }
        Expr::BinaryOp { left, right, .. }
        | Expr::IsDistinctFrom(left, right)
        | Expr::IsNotDistinctFrom(left, right) => contains_agg(fns, left) || contains_agg(fns, right),
        Expr::Between { expr, low, high, .. } => {
            contains_agg(fns, expr) || contains_agg(fns, low) || contains_agg(fns, high)
        }
        Expr::Like { expr, pattern, .. }
        | Expr::ILike { expr, pattern, .. }
        | Expr::SimilarTo { expr, pattern, .. } => {
            contains_agg(fns, expr) || contains_agg(fns, pattern)
        }
        Expr::In { expr, target: InTarget::List(list), .. } => contains_agg(fns, expr) || any(list),
        Expr::Tuple(es) => any(es),
        Expr::Array(a) => any(&a.elem),
        Expr::CompoundFieldAccess { root, access_chain } => {
            contains_agg(fns, root)
                || access_chain.iter().any(|a| match a {
                    AccessExpr::Subscript(Subscript::Index { index }) => contains_agg(fns, index),
                    _ => false,
                })
        }
        Expr::Case { operand, conditions, else_result, .. } => {
            operand.as_deref().is_some_and(|o| contains_agg(fns, o))
                || conditions
                    .iter()
                    .any(|w| contains_agg(fns, &w.condition) || contains_agg(fns, &w.result))
                || else_result.as_deref().is_some_and(|x| contains_agg(fns, x))
        }
        // A windowed call's arguments are not this query's aggregates, and `OVER` is refused anyway.
        Expr::Function(f) if f.over.is_none() => match &f.args {
            FunctionArguments::List(l) => l.args.iter().any(|a| match a {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => contains_agg(fns, x),
                _ => false,
            }),
            _ => false,
        },
        _ => false,
    }
}

/// Extract an aggregate (assumes [`is_agg_call`]); refuses unsupported modifiers.
fn agg_of(e: &Expr) -> Result<Agg> {
    let f = match e {
        Expr::Function(f) => f,
        _ => unreachable!("agg_of on non-function"),
    };
    let name = obj_name(&f.name).to_uppercase();
    // SOUNDNESS GUARD: see [`ORDER_SENSITIVE_AGGS`]. The two call-lowering sites already refuse these,
    // but neither is reached from here: an input that says `declare aggregate function array_agg(...)`
    // makes [`is_agg_call`] true and sends the call straight down the Group path. A declaration is a
    // statement about the return type, not permission to assume the bag determines the value.
    reject_order_sensitive_agg(&name, bare_name(&name))?;
    reject_unmodelled_agg(&name, bare_name(&name))?;
    // SOUNDNESS GUARD: see [`call_parts`]. An `ORDER BY` inside the parentheses, a null treatment and
    // `WITHIN GROUP` are among what it refuses; `DISTINCT`, `FILTER` and `*` are read below.
    let CallParts { args: raw_args, distinct, filter } = call_parts(f)?;
    // `FILTER (WHERE p)` is lowered by pushing the predicate into the argument as
    // `CASE WHEN p THEN arg END` (see [`AggCtx::add_agg`]), which is only faithful for aggregates
    // that skip NULL inputs. That is exactly the builtins: for anything else -- a declared
    // aggregate such as `QA_OP_ARRAYAGG` -- the rewrite would feed it a NULL per non-matching row
    // instead of dropping the row, and `array_agg` keeps NULLs. Refuse rather than guess.
    if filter.is_some() && !BUILTIN_AGGS.contains(&name.as_str()) {
        return Err(unsupported(format!("FILTER on the non-builtin aggregate {name}")));
    }
    let mut args = Vec::new();
    for a in raw_args {
        match a {
            CallArg::Star => {}
            CallArg::Expr(e) => args.push(e.clone()),
        }
    }
    // `COUNT(*) FILTER (WHERE p)` counts matching rows, so it needs *something* to count; `1` is
    // the standard stand-in and makes the rewrite below `COUNT(CASE WHEN p THEN 1 END)`.
    if filter.is_some() && args.is_empty() {
        // No other builtin aggregate this reaches has a form without an argument, so Postgres
        // rejects the call.
        if name != "COUNT" {
            return Err(schema(format!("FILTER on argument-less {name}")));
        }
        args.push(Expr::Value(
            SqlValue::Number("1".to_string(), false).with_empty_span(),
        ));
    }
    Ok(Agg { op: name, args, distinct, filter: filter.cloned() })
}

/// State for lowering expressions over a group's *output* scope (keys first, then aggregate results).
/// Aggregates encountered are accumulated into `funcs` (with their args appended to `preproj`).
///
/// Both scopes this juggles — the pre-aggregation projection and the group output — are binders the
/// frontend introduces, so positions in them become levels only after adding [`Scope::base`]
/// (reachable through `scope`). See that field for why.
#[derive(Clone)]
struct AggCtx<'a> {
    cat: &'a Catalog,
    scope: &'a Scope, // the FROM (pre-aggregation) scope
    fns: &'a Fns,
    key_vals: Vec<Value>,
    /// In the MySQL dialect, each key of `key_vals` as written ([`mysql_spelling`]); `None` for
    /// one the keys determine ([`extend_with_determined`]), and in the other dialect.
    key_spelled: Vec<Option<(Expr, Vec<bool>)>>,
    /// The expression each key the `GROUP BY` writes is, as [`lower_group_key`] gives it: for a
    /// position or an alias the select item itself, which is that key in the MySQL dialect where
    /// it holds a query ([`holds_query`]), and no other expression written alike is.
    key_exprs: Vec<&'a Expr>,
    /// In the MySQL dialect, for each key the `GROUP BY` writes, whether it is an expression and no
    /// column, which MySQL matches only with a whole select item or `ORDER BY` key
    /// ([`AggCtx::lower_at`]). A key past these, one the keys determine, is a column.
    key_whole: Vec<bool>,
    m: usize,
    preproj: Vec<Value>, // initialised to key_vals; aggregate args appended
    funcs: Vec<Value>,   // AggCall JSONs; output position = m + index
    /// In the MySQL dialect, once the select items are lowered, for `HAVING`: the bare names it
    /// reads as a select item ([`mysql_having_aliases`]), and the items as lowered.
    aliases: HashMap<String, Option<usize>>,
    items: Vec<Value>,
    /// In the SQLite dialect, of a select with no `GROUP BY`: the columns of the tables in its
    /// `FROM` that hold one value over all the rows it aggregates ([`determined`]), each read as
    /// its `MIN` ([`AggCtx::lower_at`]).
    one_valued: Vec<usize>,
}

impl AggCtx<'_> {
    /// The key `e` is, if it is one; `whole` is whether `e` is a whole select item or `ORDER BY`
    /// key ([`AggCtx::lower_at`]).
    fn key_match(&self, e: &Expr, whole: bool) -> Result<Option<usize>> {
        // An expression containing an aggregate can never *be* a GROUP BY key, and lowering it in
        // the pre-aggregation scope would trip the aggregate-in-scalar-position guard. One naming
        // a select alias is no key as written, and in that scope the name is another column, or
        // none.
        if contains_agg(self.fns, e) || self.names_alias(e) {
            return Ok(None);
        }
        let v = lower_expr(self.cat, self.scope, self.fns, e)?;
        if crate::dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: true }) {
            return Ok(self.key_vals.iter().position(|k| *k == v));
        }
        // MySQL matches an expression with a key as each is written. What the keys determine (a
        // column, a subquery over such columns) it reads off the columns, as the lowering does.
        // One that holds a query it matches with no key the `GROUP BY` writes alike: a select item
        // so is the key the `GROUP BY` names it as, by its position or alias, and no other is.
        if holds_query(e) {
            return Ok(self.key_vals.iter().zip(&self.key_spelled).enumerate().position(|(i, (k, s))| {
                *k == v && (s.is_none() || (whole && self.key_exprs.get(i).is_some_and(|x| std::ptr::eq(*x, e))))
            }));
        }
        let spelled = mysql_spelling(e);
        Ok(self.key_vals.iter().zip(&self.key_spelled).enumerate().position(|(i, (k, s))| {
            *k == v && s.as_ref().is_none_or(|s| *s == spelled) && (whole || self.key_whole.get(i) != Some(&true))
        }))
    }

    fn add_agg(&mut self, a: Agg) -> Result<Value> {
        // `agg(x) FILTER (WHERE p)` folds over the rows where `p` holds. There is nothing in the
        // prover's `AggCall` to say so, but for an aggregate that skips NULL inputs the standard
        // rewrite says it anyway: `agg(CASE WHEN p THEN x END)` hands the fold a NULL for every
        // non-matching row, and the `ignoreNulls` flag set below then drops exactly those rows.
        // `p` is evaluated in the pre-aggregation scope, like the aggregate's own arguments.
        // [`agg_of`] has already restricted this to the builtins, whose null-skipping is what makes
        // the rewrite an identity rather than an approximation.
        let filter = match &a.filter {
            Some(p) => Some(lower_bool(self.cat, self.scope, self.fns, p)?),
            None => None,
        };
        let mut read = Vec::new();
        if let Some(p) = &filter {
            ir_levels(p, &mut read);
        }
        let mut lowered = Vec::new();
        for arg in &a.args {
            let v = lower_expr(self.cat, self.scope, self.fns, arg)?;
            ir_levels(&v, &mut read);
            lowered.push(v);
        }
        if reads_only_enclosing_columns(self.scope, &read) {
            return Err(unsupported(format!(
                "aggregate {} over columns of an enclosing query only (it belongs to that query)",
                a.op
            )));
        }
        reject_float_summing(&a.op, &lowered)?;
        let mut operand: Vec<Value> = Vec::new();
        for mut v in lowered {
            if let Some(p) = &filter {
                // A NULL of the argument's own type, so `make_case` finds the branches already in
                // agreement and leaves the NULL uncast -- a cast one would stop testing as null.
                let null_v = json!({ "operator": "NULL", "operand": [], "type": ty_of(&v) });
                v = make_case(vec![p.clone(), v, null_v]);
            }
            let pos = self.preproj.len();
            let ty = ty_of(&v);
            self.preproj.push(v);
            operand.push(json!({ "column": self.scope.base + pos, "type": ty }));
        }
        // The declaration is looked up the same way [`is_agg_call`] found it — qualified, then bare.
        // Keying on `a.op` alone would recognise `public.myagg` as an aggregate and then miss its
        // declared return type, falling through to the argument's type below.
        let declared = fn_decl(self.fns, &a.op, bare_name(&a.op))
            .filter(|d| d.aggregate)
            .map(|d| d.ret.clone());
        let rty = if a.op == "COUNT" {
            "INTEGER".to_string()
        } else if let Some(d) = declared {
            d
        } else if let Some(t) = opaque_agg_ret(&a.op) {
            t.to_string()
        } else if (a.op == "AVG" || a.op == "SUM")
            && operand.first().is_some_and(|f| ty_of(f) == "INTEGER")
        {
            // SOUNDNESS GUARD. `avg` over `smallint`, `integer` or `bigint` returns `numeric`, the
            // IR's REAL: the mean of `{0, 1}` is `0.5`. Typed like its operand, it was an integer to
            // the provers, and QED proved `avg(a) = 0` equivalent to `avg(a) < 1 AND avg(a) > -1`.
            // It has `numeric`'s `=` too, which is not identity: `avg` over `{19999}` prints
            // `19999.0000000000000000` and over `{39998, 0}` `19999.000000000000`, so a read of it
            // that can tell the two apart, a cast to text or a division, is [`crate::equality`]'s.
            //
            // `sum` over `smallint` or `integer` returns `bigint`, but over `bigint` it returns
            // `numeric`, and the IR has one INTEGER for every width, so it cannot tell which. Typed
            // as an integer, `sum(g) / 2` over a `bigint` was an integer division to the provers,
            // which `numeric` division is not (`1 / 2` is `0.5`), and QED proved `sum(g) / 2 = 0`
            // equivalent to `sum(g) / 2 < 1 AND sum(g) / 2 > -1`; `count`, a `bigint`, made a sum
            // over it the same. So an integer `sum` is typed as the type both results fit: a
            // `numeric`, whose value is an integer. Every read of it on which a `bigint` and an
            // integer-valued `numeric` agree, a comparison or `+`, passes [`crate::equality`]; a
            // division does not, and is refused unless both queries are one plan. The cost is a
            // `sum` over an `integer` divided, an integer division Postgres would compute.
            //
            // Over `numeric` the operand's type is already right, and over a float the call is
            // refused ([`FLOAT_SUMMING_AGGS`]).
            "REAL".to_string()
        } else if let Some(f) = operand.first() {
            ty_of(f)
        } else {
            "INTEGER".to_string()
        };
        // `ignoreNulls` tells the prover whether to restrict the aggregate's input to rows where
        // every argument is non-NULL. That is exactly the semantics of the builtins when they have
        // arguments: `COUNT(x)`/`SUM(x)`/`AVG`/`MIN`/`MAX` all skip NULL inputs. Emitting `false`
        // here (as Calcite's `ignoreNulls()` does, since it means the unrelated `IGNORE NULLS`
        // window modifier) makes the prover count NULL rows, which collapses `COUNT(x)` into
        // `COUNT(*)` -- a false positive.
        //
        // Two cases must stay `false`:
        //   * no arguments (`COUNT(*)`): the prover applies the filter to the *whole source row*,
        //     which would count only rows with no NULL in any column.
        //   * uninterpreted aggregates, whether declared or from [`OPAQUE_AGGS`]: their null
        //     handling is not something we model (`array_agg` keeps NULLs, `string_agg` drops them),
        //     and `false` is the incomplete-not-unsound direction -- it distinguishes bags that
        //     differ only in NULLs rather than conflating them.
        let ignore_nulls = !operand.is_empty() && BUILTIN_AGGS.contains(&a.op.as_str());
        self.funcs.push(json!({
            "operator": a.op, "operand": operand, "type": rty,
            "distinct": a.distinct, "ignoreNulls": ignore_nulls,
        }));
        Ok(json!({ "column": self.scope.base + self.m + self.funcs.len() - 1, "type": rty }))
    }

    /// Whether `e` names one of [`AggCtx::aliases`] bare.
    fn names_alias(&self, e: &Expr) -> bool {
        !self.aliases.is_empty()
            && sqlparser::ast::visit_expressions(e, |x| match x {
                Expr::Identifier(id) if self.aliases.contains_key(&fold_name(id)) => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            })
            .is_break()
    }

    /// Lower a select item, or an `ORDER BY` key, over the groups ([`AggCtx::lower_at`]).
    fn lower_whole(&mut self, e: &Expr) -> Result<Value> {
        self.lower_at(e, true)
    }

    /// Lower a part of a select item or of an `ORDER BY` key, or a `HAVING`, over the groups
    /// ([`AggCtx::lower_at`]).
    fn lower_post(&mut self, e: &Expr) -> Result<Value> {
        self.lower_at(e, false)
    }

    /// Lower an expression that lives in the post-aggregation scope (group keys + aggregate results).
    ///
    /// MySQL matches a `GROUP BY` key that is an expression with a select item or an `ORDER BY` key
    /// that is that expression whole, and with nothing else: on the reference server
    /// `SELECT (team + 1) * 2 … GROUP BY team + 1` is ERROR 1055, though `team + 1` is one value in
    /// each group, and so is `ORDER BY (team + 1) * 2`, where `ORDER BY team + 1` runs. A name of
    /// `HAVING` it looks up among the select items and the keys that are columns alone
    /// ([`mysql_having_names`]). So in that dialect such a key is matched only where `whole` says
    /// `e` is a whole item or key; a part of one is read through its columns, as far as the keys
    /// are those columns or determine them, and refused where they do not. A key that is a column,
    /// and one the keys determine, is matched anywhere, as PostgreSQL matches every key.
    fn lower_at(&mut self, e: &Expr, whole: bool) -> Result<Value> {
        if let Expr::Identifier(id) = e {
            let name = fold_name(id);
            match self.aliases.get(&name) {
                Some(Some(i)) => return Ok(self.items[*i].clone()),
                Some(None) => {
                    return Err(unsupported(format!(
                        "in the MySQL dialect, HAVING names {name}, a select alias that two select items answer \
                         to, or a GROUP BY key by its position, by another alias of its item or as a column of a \
                         query around: MySQL reads one of them by rules not followed here"
                    )));
                }
                None => {}
            }
        }
        if is_agg_call(self.fns, e) {
            let a = agg_of(e)?;
            return self.add_agg(a);
        }
        if let Some(j) = self.key_match(e, whole)? {
            return Ok(json!({ "column": self.scope.base + j, "type": ty_of(&self.key_vals[j]) }));
        }
        // In the SQLite dialect, a column of a table in the `FROM` of a select with no `GROUP BY`:
        // SQLite reads it off one of the rows, and gives NULL where there is none. Where every row
        // has one value there, that is the least of them, and `MIN` is NULL over no row too.
        if !self.one_valued.is_empty() && matches!(e, Expr::Identifier(_) | Expr::CompoundIdentifier(_)) {
            if let Ok(v) = lower_expr(self.cat, self.scope, self.fns, e) {
                if plain_col(&v).is_some_and(|level| self.one_valued.contains(&level)) {
                    let least = Agg { op: "MIN".to_string(), args: vec![e.clone()], distinct: false, filter: None };
                    return self.add_agg(least);
                }
            }
        }
        match e {
            Expr::Nested(i) => self.lower_at(i, whole),
            Expr::Value(v) => lower_value(&v.value),
            // A sub-chain can itself be a GROUP BY key, so the descent stops at one.
            Expr::BinaryOp { left, op, right } if matches!(op, BinaryOperator::And | BinaryOperator::Or) => {
                let parts = chain_operands(left, op, right, |x| Ok(self.key_match(x, false)?.is_some()))?;
                let parts =
                    parts.into_iter().map(|x| Ok(coerce_bool(self.lower_post(x)?))).collect::<Result<_>>()?;
                Ok(connective(op, parts))
            }
            Expr::BinaryOp { left, op, right } => {
                use BinaryOperator::*;
                let l = self.lower_post(left)?;
                let r = self.lower_post(right)?;
                let (s, t) = binop(op, &l, &r)?;
                if matches!(op, Eq | NotEq | Lt | Gt | LtEq | GtEq) {
                    // A group key or an aggregate is not a column of the scope, so its collation is
                    // not traced here: it is the default one only when no column the pair reads
                    // declares another (see `collation`).
                    let cat = self.cat;
                    crate::collation::compare(&s, l, r, |_, _| {
                        if crate::collation::varies(cat) {
                            Err(unsupported(
                                "an order comparison of strings after grouping, where a column the pair reads \
                                 declares a collation",
                            ))
                        } else {
                            Ok(Some(crate::collation::Collation::Default))
                        }
                    })
                } else {
                    Ok(make_arith(&s, l, r, &t))
                }
            }
            Expr::UnaryOp { op, expr } => {
                let inner = self.lower_post(expr)?;
                unary(op, inner)
            }
            Expr::IsNull(i) => Ok(json!({ "operator": "IS NULL", "operand": [self.lower_post(i)?], "type": "BOOLEAN" })),
            Expr::IsNotNull(i) => Ok(json!({ "operator": "IS NOT NULL", "operand": [self.lower_post(i)?], "type": "BOOLEAN" })),
            Expr::Cast { expr, data_type, .. } => {
                Ok(lower_cast(self.lower_post(expr)?, data_type))
            }
            Expr::Case { operand, conditions, else_result, .. } => {
                if operand.is_some() {
                    return Err(unsupported("simple CASE in post-aggregate position"));
                }
                let mut ops: Vec<Value> = Vec::new();
                for w in conditions {
                    ops.push(self.lower_post(&w.condition)?);
                    ops.push(self.lower_post(&w.result)?);
                }
                let else_v = match else_result {
                    Some(e) => self.lower_post(e)?,
                    None => json!({ "operator": "NULL", "operand": [], "type": "INTEGER" }),
                };
                ops.push(else_v);
                Ok(make_case(ops))
            }
            Expr::Function(f) => {
                // NULL of a grouping column's type, for a grouping set that leaves it out
                // ([`NULL_OF`]): the column is read in the FROM scope, whatever this branch groups by.
                if let Some(x) = null_of_arg(f) {
                    let v = lower_expr(self.cat, self.scope, self.fns, x)?;
                    return Ok(typed_null(&ty_of(&v)));
                }
                // a scalar function over keys/aggregates (is_agg_call already returned false)
                let (name, bare) = fn_names(f);
                // SOUNDNESS GUARD, the same as `lower_expr`'s.
                reject_call_by_name(&name, &bare)?;
                let args = scalar_args(f, &name)?;
                let operand = args.iter().map(|e| self.lower_post(e)).collect::<Result<Vec<_>>>()?;
                // MySQL's dates and its `ROUND`, as `lower_expr` reads them.
                if let Some(v) = crate::mysql::date_call(&name, &operand) {
                    return v;
                }
                if let Some(v) = crate::mysql::round_call(&name, &args, &operand) {
                    return v;
                }
                if let Some(v) = crate::sqlite::call(&name, &operand) {
                    return Ok(v);
                }
                let ret = crate::equality::call_type(&name, &operand, fn_ret(self.fns, &name, &bare));
                let operand = if crate::equality::returns_an_argument(&name) {
                    coerce_select_args(&name, operand, &ret)?
                } else {
                    operand
                };
                Ok(json!({ "operator": name, "operand": operand, "type": ret }))
            }
            Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
                Err(unsupported("column not functionally dependent on GROUP BY"))
            }
            Expr::Array(arr) => {
                array_shape(arr)?;
                let elems = arr.elem.iter().map(|x| self.lower_post(x)).collect::<Result<Vec<_>>>()?;
                Ok(array_call(elems))
            }
            Expr::CompoundFieldAccess { root, access_chain } => {
                let mut operand = vec![self.lower_post(root)?];
                for i in subscript_indices(access_chain)? {
                    operand.push(self.lower_post(i)?);
                }
                Ok(subscript_call(operand))
            }
            other => Err(unsupported(format!("post-aggregate expression {other:?}"))),
        }
    }
}

/// Refuse a pattern spelled `ALL(..)`, `ANY(..)` or `SOME(..)`.
///
/// sqlparser reads `s LIKE ALL($1)` as a `LIKE` whose pattern is a call to a function named `ALL`
/// (only `LIKE ANY` gets its own flag, refused above). Lowered that way it is one match against one
/// opaque pattern, which a prover reads as strict -- but the quantified form is not:
/// `NULL LIKE ALL('{}')` is TRUE, as an `ALL` over no elements is.
fn refuse_quantified_pattern(op: &str, pattern: &Expr) -> Result<()> {
    if let Expr::Function(f) = pattern {
        if let [part] = f.name.0.as_slice() {
            if let Some(id) = part.as_ident() {
                let q = id.value.to_uppercase();
                if id.quote_style.is_none() && matches!(q.as_str(), "ALL" | "ANY" | "SOME") {
                    return Err(unsupported(format!("{op} {q}(..)")));
                }
            }
        }
    }
    Ok(())
}

/// The absolute column level a lowered expression *is*, if it is a bare column reference.
fn plain_col(v: &Value) -> Option<usize> {
    if v.get("operand").is_some() {
        return None;
    }
    v.get("column").and_then(|c| c.as_u64()).map(|c| c as usize)
}

/// Whether the grouped levels pin down `level` — i.e. whether they contain every column of some
/// declared key of the same binding.
///
/// Postgres accepts a non-grouped column when it is functionally dependent on the GROUP BY, and this
/// is that rule: group on a table's primary key and each group holds rows from a single row of that
/// table, so every other column of it is constant within the group.
///
/// Both restrictions are load-bearing:
///
///   * **the key must be the primary key** ([`crate::catalog::Table::primary_key`]). A `NOT NULL` `UNIQUE` column, or
///     one with a unique index, makes the column constant in a group just as well, but Postgres reads
///     no dependence off it and rejects the query (`column must appear in the GROUP BY clause`).
///     Lowering it would give a proof about a query that does not run. A nullable `UNIQUE` would be
///     wrong besides: it permits many rows with a NULL key, and `GROUP BY` puts all of them in one
///     group, so on `T(u UNIQUE, b)` holding `{(NULL,1), (NULL,2)}` `b` is not constant in it.
///   * **the key must be grouped on the same binding.** [`Scope::binding_of`] resolves the level to
///     a relation *instance*, so under `t AS a JOIN t AS b`, grouping on `a.id` does not license
///     reading `b.name`.
///
/// An outer join does not break it. If the binding is on the nullable side, an unmatched row has
/// NULL for the whole key *and* for the dependent column; since a real row cannot have a NULL key,
/// the all-NULL group is exactly the unmatched rows and the column is constant (NULL) across it.
fn key_determines(cat: &Catalog, scope: &Scope, grouped: &[usize], level: usize) -> bool {
    let Some((b, _)) = scope.binding_of(level) else { return false };
    let Some(t) = b.table else { return false };
    let tbl = &cat.tables[t];
    let pk = &tbl.primary_key;
    !pk.is_empty() && pk.iter().all(|&ci| tbl.nullable.get(ci) == Some(&false) && grouped.contains(&(b.offset + ci)))
}

/// Every column level a lowered expression references.
///
/// `{"column": n}` is the IR's only way to name a value from the scope, so collecting that one key
/// over the whole tree cannot miss a reference — including references buried in a subquery, which is
/// the case [`constant_per_group`] needs and which a walk of the *SQL* cannot promise without an arm
/// for every expression variant. The other integer the IR carries, `{"scan": i}`, is a catalog index
/// rather than a level and is correctly ignored.
fn ir_levels(v: &Value, out: &mut Vec<usize>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                match (k.as_str(), x.as_u64()) {
                    ("column", Some(n)) => out.push(n as usize),
                    _ => ir_levels(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| ir_levels(x, out)),
        _ => {}
    }
}

/// Whether an aggregate whose arguments and `FILTER` read the column levels `read` belongs to an
/// enclosing query rather than to the one being lowered over `scope`.
///
/// SOUNDNESS GUARD. Postgres gives an aggregate to the innermost query level its arguments read a
/// column of: if the arguments and the `FILTER` contain only outer-level variables, "the aggregate
/// then belongs to the nearest such outer level, and is evaluated over the rows of that query"
/// (manual, 4.2.7). In `SELECT (SELECT count(t.a) FROM u) FROM t`, `count(t.a)` folds over `t` and
/// makes the outer query an aggregate one, returning one row. Lowered where it is written, it folds
/// over `u` instead, once per row of `t`. The IR has no way to say an aggregate is an enclosing
/// query's, so such a call is refused.
///
/// Levels are absolute ([`crate::scope`]), so the test is arithmetic: below [`Scope::base`] is an
/// enclosing query's column, within this query's own bindings is its own, and above both is a column
/// bound by a subquery inside the argument, which Postgres does not count either. An aggregate that
/// reads no column at all (`count(*)`, `count(1)`) is this query's.
fn reads_only_enclosing_columns(scope: &Scope, read: &[usize]) -> bool {
    let own = |l: usize| scope.inner().iter().any(|b| l >= b.offset && l < b.offset + b.cols.len());
    read.iter().any(|&l| l < scope.base) && !read.iter().any(|&l| own(l))
}

/// Whether a lowered expression takes a single value within each group.
///
/// [`key_determines`] lifted from a column to an expression: an expression is a function of the
/// columns it reads, so if every one of them is constant within a group then so is it.
fn constant_per_group(cat: &Catalog, scope: &Scope, grouped: &[usize], v: &Value) -> bool {
    let mut levels = Vec::new();
    ir_levels(v, &mut levels);
    levels.iter().all(|&l| {
        // A level no binding in scope covers was minted by a binder *inside* the expression — a
        // subquery's own FROM — so it is bound there and ranges over that subquery's rows, not this
        // query's. Nesting numbers those levels above every binding in scope (a nested query's own
        // columns start at the enclosing context's total width), so they cannot be mistaken for one.
        scope.binding_of(l).is_none()
            || grouped.contains(&l)
            || key_determines(cat, scope, grouped, l)
    })
}

/// Collect the expressions a post-aggregation expression reads, already lowered — the candidates for
/// the key list. Each is a candidate only; [`extend_with_determined`] decides.
///
/// Mirrors [`AggCtx::lower_post`]'s traversal, and the two ways it differs from a plain walk are the
/// point. It stops at an aggregate call, because those arguments are read per input row rather than
/// per group and turning one into a group key would split the very groups it folds over — `GROUP BY
/// t.id ... sum(p.amount)` must not group on `p.amount`. And it descends only through the shapes
/// `lower_post` descends through, so a variant missing here is one `lower_post` refuses anyway: the
/// cost of falling behind it is a refusal, never a key that should not be there.
fn post_columns(cat: &Catalog, scope: &Scope, fns: &Fns, e: &Expr, out: &mut Vec<Value>) {
    if is_agg_call(fns, e) {
        return;
    }
    match e {
        Expr::Identifier(id) => {
            if let Ok(v) = col_ref(scope, None, &fold_name(id)) {
                out.push(v);
            }
        }
        Expr::CompoundIdentifier(parts) => {
            if let [q, col] = &parts[..] {
                if let Ok(v) = col_ref(scope, Some(&fold_name(q)), &fold_name(col)) {
                    out.push(v);
                }
            }
        }
        Expr::Nested(i)
        | Expr::UnaryOp { expr: i, .. }
        | Expr::IsNull(i)
        | Expr::IsNotNull(i)
        | Expr::Cast { expr: i, .. } => post_columns(cat, scope, fns, i, out),
        Expr::BinaryOp { left, right, .. } => {
            post_columns(cat, scope, fns, left, out);
            post_columns(cat, scope, fns, right, out);
        }
        Expr::Array(a) => {
            for x in &a.elem {
                post_columns(cat, scope, fns, x, out);
            }
        }
        Expr::CompoundFieldAccess { root, access_chain } => {
            post_columns(cat, scope, fns, root, out);
            for a in access_chain {
                if let AccessExpr::Subscript(Subscript::Index { index }) = a {
                    post_columns(cat, scope, fns, index, out);
                }
            }
        }
        Expr::Case { conditions, else_result, .. } => {
            for w in conditions {
                post_columns(cat, scope, fns, &w.condition, out);
                post_columns(cat, scope, fns, &w.result, out);
            }
            if let Some(x) = else_result {
                post_columns(cat, scope, fns, x, out);
            }
        }
        Expr::Function(f) => {
            if let Ok(parts) = call_parts(f) {
                for a in parts.args {
                    if let CallArg::Expr(x) = a {
                        post_columns(cat, scope, fns, x, out);
                    }
                }
            }
        }
        // The subquery-bearing shapes, which `lower_post` has no post-aggregate rule for at all. The
        // dependence lifts from a column to a whole expression unchanged — see [`constant_per_group`]
        // — so offering the expression itself as a key is what lets `lower_post` match it. Whether it
        // *is* determined is decided there; an expression that is not simply stays refused, as
        // `GROUP BY $5, $6` with a projection reading `tags` must.
        //
        // Offered whole rather than descended into: none of the columns inside are reachable
        // individually in the post-group scope, so collecting them would only propose keys that
        // split groups. The list is an allowlist so that adding a shape is a deliberate act; leaving
        // one out costs a refusal, never a wrong key.
        // The guard is because an aggregate of *this* query inside the candidate would be lowered in
        // the wrong scope. One inside the subquery belongs to the subquery, and `contains_agg` stops
        // at that boundary, so `EXISTS (SELECT ... sum(x) ...)` is still offered.
        Expr::Exists { .. }
        | Expr::Subquery(_)
        | Expr::In { target: InTarget::Subquery(_), .. }
        | Expr::AnyOp { .. }
        | Expr::AllOp { .. }
            if !contains_agg(fns, e) =>
        {
            if let Ok(v) = lower_expr(cat, scope, fns, e) {
                out.push(v);
            }
        }
        _ => {}
    }
}

/// Append the columns the GROUP BY functionally determines to the key list, so they lower as keys.
///
/// The rewrite is to group on `keys ++ determined` instead of `keys`. Under the dependence that is
/// the same partition — every determined column is already constant within a group, so adding it
/// splits nothing — and it is the only lowering available: the prover's post-group scope holds the
/// keys and the aggregate results, with no way to name a column that is neither.
///
/// Dependence is tested against the *declared* keys only, computed before any column is appended, so
/// the result does not depend on the order candidates are visited.
///
/// `columns` says, of each key, whether it may count as grouping by the column it lowers to: in the
/// MySQL dialect only where it is written as that column. Returns the columns the dependence is read
/// from: those keys, and in the MySQL and SQLite dialects what they determine ([`determined`]). A
/// name of `aliases`, which `HAVING` reads as a select item ([`mysql_having_aliases`]), is no column
/// there.
fn extend_with_determined(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    s: &Select,
    key_vals: &mut Vec<Value>,
    columns: &[bool],
    aliases: &HashMap<String, Option<usize>>,
) -> Vec<usize> {
    let mut grouped: Vec<usize> =
        key_vals.iter().zip(columns).filter(|(_, c)| **c).filter_map(|(v, _)| plain_col(v)).collect();
    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: true }) && !key_vals.is_empty() {
        grouped = determined(cat, scope, s, &grouped);
    }
    if grouped.is_empty() {
        return grouped;
    }
    let mut cands: Vec<Value> = Vec::new();
    for it in &s.projection {
        if let Some(e) = item_expr(it) {
            post_columns(cat, scope, fns, e, &mut cands);
        }
    }
    if let Some(h) = &s.having {
        let mut h = h.clone();
        let _ = sqlparser::ast::visit_expressions_mut(&mut h, |x: &mut Expr| {
            if matches!(x, Expr::Identifier(id) if aliases.contains_key(&fold_name(id))) {
                *x = Expr::Value(SqlValue::Null.into());
            }
            ControlFlow::<()>::Continue(())
        });
        post_columns(cat, scope, fns, &h, &mut cands);
    }
    for v in cands {
        if key_vals.contains(&v) {
            continue;
        }
        if constant_per_group(cat, scope, &grouped, &v) {
            key_vals.push(v);
        }
    }
    grouped
}

/// In the MySQL and SQLite dialects, the columns of this query that hold one value in each group
/// of `grouped`, the columns its `GROUP BY` keys are: those, and what they determine.
///
/// MySQL 8.4 reads a dependence off more than PostgreSQL's primary key (`ONLY_FULL_GROUP_BY`,
/// "detection of functional dependence"), and accepts the queries that rest on it. SQLite accepts
/// every column outside the `GROUP BY` and reads it off one row of the group, so a query that names
/// one runs, and returns one answer where that column is one value in the group. Of what holds,
/// this takes the part that holds of every row the query groups, until nothing more follows:
///
/// * the columns of a table instance where it determines every column of a `UNIQUE` key whose
///   columns are all `NOT NULL`, a primary key among them ([`crate::catalog::Table::not_null_keys`]).
///   A row of the instance that an outer join fills with NULL has NULL for the key and for the rest,
///   so a group of it holds those rows alone ([`key_determines`]);
/// * a column `x` of an equality `x = y` between two columns of this query, written as one of the
///   conjuncts of `WHERE` or of the `ON` of an inner join, where it determines `y`, and the other
///   way round. A row of the join has `x` and `y` equal and not NULL, or, where a later outer join
///   fills both with NULL, both NULL;
/// * a column `x` of an equality `x = v` with a value written out, as a conjunct of `WHERE`: every
///   row the query groups has that `x`. Not of an `ON`, since a later outer join may fill `x` with
///   NULL on some of the rows and not on others.
///
/// Only an equality of two values of one kind (two numbers, two strings, two dates, two dates and
/// times): of two kinds, the equality converts one, and many values of it are equal to one of the
/// other (`'1'` and `'01'` to the integer 1). MySQL reads a dependence off that too, and returns one
/// of the strings for a group that holds both. What MySQL reads besides (an `ON` of an outer join,
/// a derived table's keys) is not read, which refuses the queries resting on it.
///
/// **In the SQLite dialect** a key need not say `NOT NULL`. SQLite holds two rows apart by a
/// `UNIQUE` key, a `PRIMARY KEY` that is not the row id among them, only where neither has a NULL
/// in it ([`crate::sqlite`], "A primary key may hold NULL"), so many rows with a NULL key may share
/// a group. A column of the key that is in one of the equalities above is in no such row: the
/// equality holds of every row the query groups, or of every row that the outer join did not fill,
/// and it does not hold of a NULL. So a key counts where each of its columns says `NOT NULL` or is
/// in such an equality: the rows of a group then have the instance filled with NULL, all of them, or
/// agree on a key with no NULL in it, and are one row of the table.
///
/// The kinds are the two the plan has of a SQLite column that an equality reads as written, a whole
/// number and a string. Two whole numbers are equal where they are one number. Two strings are
/// equal where they are the same bytes: of two text columns SQLite converts neither, and of a
/// column declared a date it converts the other side to a number where that spells one, which a
/// value of the date column (text that spells no number, as the typed rows have it) is not equal
/// to. A float column is of neither kind here, and what it is equal to is not read.
///
/// A SQLite select that aggregates with no `GROUP BY` has one group, of all its rows, and is asked
/// this with no column grouped ([`lower_aggregate`]): what follows is what `WHERE` holds to a value
/// written out, and what that determines.
fn determined(cat: &Catalog, scope: &Scope, s: &Select, grouped: &[usize]) -> Vec<usize> {
    use std::collections::BTreeSet;
    fn conjuncts<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
        match crate::casts::unwrap_nested(e) {
            Expr::BinaryOp { left, op: BinaryOperator::And, right } => {
                conjuncts(left, out);
                conjuncts(right, out);
            }
            x => out.push(x),
        }
    }
    let kind = |ty: &str| match ty {
        "INTEGER" | "REAL" => Some(0),
        "VARCHAR" => Some(1),
        "DATE" => Some(2),
        "TIMESTAMP" => Some(3),
        _ => None,
    };
    // A column of this query's own tables, and the kind of its values.
    let column = |e: &Expr| {
        let (qual, name) = column_name(e)?;
        let (level, ty) = scope.try_resolve(qual.as_deref(), &name).ok().flatten()?;
        own_level(scope, level).then_some(())?;
        Some((level, kind(&ty)?))
    };
    // The kind of a value written out.
    let written = |e: &Expr| match crate::casts::unwrap_nested(e) {
        Expr::Value(v) => match &v.value {
            SqlValue::Number(..) => Some(vec![0]),
            SqlValue::SingleQuotedString(_) | SqlValue::DoubleQuotedString(_) => Some(vec![1, 2, 3]),
            _ => None,
        },
        _ => None,
    };
    let mut filters = Vec::new();
    if let Some(w) = &s.selection {
        conjuncts(w, &mut filters);
    }
    let mut ons = Vec::new();
    for from in &s.from {
        for join in &from.joins {
            if let JoinOperator::Join(JoinConstraint::On(c)) | JoinOperator::Inner(JoinConstraint::On(c)) =
                &join.join_operator
            {
                conjuncts(c, &mut ons);
            }
        }
    }
    let mut pairs = Vec::new();
    let mut det: BTreeSet<usize> = grouped.iter().copied().collect();
    // The columns in an equality read here: NULL in no row but one an outer join filled.
    let mut never_null: BTreeSet<usize> = BTreeSet::new();
    for (c, filter) in filters.iter().map(|c| (c, true)).chain(ons.iter().map(|c| (c, false))) {
        let Expr::BinaryOp { left, op: BinaryOperator::Eq, right } = c else { continue };
        match (column(left), column(right)) {
            (Some((x, k)), Some((y, l))) if k == l => {
                pairs.push((x, y));
                never_null.extend([x, y]);
            }
            (Some((x, k)), None) | (None, Some((x, k))) if filter => {
                let value = if column(left).is_some() { right } else { left };
                if written(value).is_some_and(|kinds| kinds.contains(&k)) {
                    det.insert(x);
                    never_null.insert(x);
                }
            }
            _ => {}
        }
    }
    // SQLite's key: one whose every column says NOT NULL or is in an equality.
    let sqlite = crate::dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true });
    loop {
        let before = det.len();
        for &(x, y) in &pairs {
            if det.contains(&x) || det.contains(&y) {
                det.insert(x);
                det.insert(y);
            }
        }
        for b in scope.inner() {
            let Some(t) = b.table else { continue };
            let table = &cat.tables[t];
            let keyed = if sqlite {
                table.keys.iter().any(|k| {
                    !k.is_empty()
                        && k.iter().all(|&ci| {
                            let level = b.offset + ci;
                            det.contains(&level)
                                && (table.nullable.get(ci) == Some(&false) || never_null.contains(&level))
                        })
                })
            } else {
                table.not_null_keys().any(|k| k.iter().all(|&ci| det.contains(&(b.offset + ci))))
            };
            if keyed {
                det.extend(b.offset..b.offset + b.cols.len());
            }
        }
        if det.len() == before {
            break;
        }
    }
    det.into_iter().collect()
}

/// Lower one `GROUP BY` item, falling back to a select-list alias when the FROM scope has no such
/// column.
///
/// ```text
/// SELECT event_id AS eid, count(*) FROM events GROUP BY eid
/// ```
///
/// Postgres accepts that: a **bare, unqualified** `GROUP BY` name may name an output column. The
/// keys here are lowered against the FROM scope, where an alias the projection introduces does not
/// exist — and it cannot simply be looked up in `out_cols`, because those do not exist yet either
/// (the projection is lowered *after* the grouping, over the post-aggregation scope). So the alias
/// is resolved syntactically, out of `s.projection`, and the expression it names is lowered in its
/// place. That is the same relation `GROUP BY <that expression>` would produce, which is why
/// [`extend_with_determined`] and the identity elision above keep working unchanged: the key holds
/// the expression's value either way, so the projection item carrying the alias still matches it.
///
/// **The FROM scope is tried first, and that ordering is the rule rather than an optimization.**
/// Postgres resolves a `GROUP BY` name as an input column when one exists and only then as an
/// output column, so an input column of the same name has to win.
///
/// Everything else declines rather than guesses:
///
/// * a **qualified** name (`t.x`) never denotes an output column, so the fallback is not taken;
/// * nor for a name the FROM scope has but refused to read (an outer `USING`'s merged column), or
///   that may be a column whose name is not known: either is an input column in Postgres;
/// * **two select items sharing the alias** is a resolution question with no right answer, refused
///   exactly as [`resolve_order_key`] refuses the same ambiguity for `ORDER BY`;
/// * an alias over an **aggregate** is rejected by Postgres itself, so lowering it would be
///   lowering a query that does not run;
/// * when the alias path also fails, the **original** error is what is reported — the fallback
///   should not move a row's blocker onto a construct that was never the cause.
///
/// A whole number is a position in the select list, and the key the item there ([`group_position`]).
///
/// Beside the value, the expression it is the value of: `e`, or the select item a position or the
/// alias names.
fn lower_group_key<'a>(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    s: &'a Select,
    e: &'a Expr,
) -> Result<(Value, &'a Expr)> {
    // `GROUP BY 1` is a 1-based position in the select list, not the integer 1.
    if let Some(item) = group_position(fns, s, e)? {
        return Ok((lower_expr(cat, scope, fns, item)?, item));
    }
    // The lookup below reads a bare name as a column of a query around before it reads it as a
    // select alias. MySQL and SQLite, as Postgres, read the alias there.
    let dialect = crate::dialect::current();
    let mysql = dialect.pick(ByDialect { postgres: false, mysql: true, sqlite: false });
    let own_reader = dialect.pick(ByDialect { postgres: None, mysql: Some("MySQL"), sqlite: Some("SQLite") });
    if let (Some(database), Expr::Identifier(id)) = (own_reader, e) {
        let name = fold_name(id);
        // MySQL looks the name up among the select items first, and rejects the query where two
        // answer to it that are not one column (ERROR 1052), which Postgres, reading a column of
        // the query's tables first, accepts.
        let answering = if mysql { answering_items(s, &name) } else { Vec::new() };
        if let [(_, first), rest @ ..] = answering.as_slice() {
            if rest.iter().any(|(_, x)| crate::casts::unwrap_nested(x) != crate::casts::unwrap_nested(first)) {
                return Err(unsupported(format!(
                    "in the MySQL dialect, the GROUP BY key {name}, which two select items answer to: MySQL \
                     rejects it unless they are one column (ERROR 1052)"
                )));
            }
        }
        let around = matches!(scope.try_resolve(None, &name), Ok(Some((level, _))) if !own_level(scope, level));
        let alias = |it: &SelectItem| matches!(it, SelectItem::ExprWithAlias { alias, .. } if fold_name(alias) == name);
        if around && s.projection.iter().any(alias) {
            return Err(unsupported(format!(
                "in the {database} dialect, the GROUP BY key {name}, which is a select alias and a column of a \
                 query around: {database} groups by the select item"
            )));
        }
    }
    let err = match lower_expr(cat, scope, fns, e) {
        Ok(v) => return Ok((v, e)),
        Err(err) => err,
    };
    let Expr::Identifier(id) = e else { return Err(err) };
    // Only a name that no input column could be falls back to the select list. One that a binding
    // has, or that may be a column whose name is not known ([`Scope::try_resolve`]'s `Err`), is an
    // input column in Postgres, whatever this frontend made of it, so it keeps its refusal.
    if !matches!(scope.try_resolve(None, &fold_name(id)), Ok(None)) {
        return Err(err);
    }
    match alias_target(fns, s, id)? {
        Some(target) => Ok((lower_expr(cat, scope, fns, target)?, target)),
        None => Err(err),
    }
}

/// The expression a select-list alias names, for [`lower_group_key`]'s fallback.
///
/// `Ok(None)` means no item carries the alias — the caller keeps its original error. `Err` is for
/// the two cases where an item does carry it but using it would be wrong.
fn alias_target<'a>(fns: &Fns, s: &'a Select, id: &sqlparser::ast::Ident) -> Result<Option<&'a Expr>> {
    let name = fold_name(id);
    let found: Vec<&Expr> = s
        .projection
        .iter()
        .filter_map(|it| match it {
            SelectItem::ExprWithAlias { expr, alias } if fold_name(alias) == name => Some(expr),
            _ => None,
        })
        .collect();
    match found.as_slice() {
        [e] if contains_agg(fns, e) => Err(schema(format!("aggregate in GROUP BY key {name}"))),
        [e] => Ok(Some(*e)),
        [] => Ok(None),
        // Postgres accepts one expression aliased twice, and rejects two different ones.
        [e, rest @ ..] if rest.iter().all(|r| r == e) => {
            Err(unsupported(format!("GROUP BY key {name} names one expression twice")))
        }
        _ => Err(schema(format!("ambiguous GROUP BY key {name}"))),
    }
}

/// The select item a `GROUP BY` key names by its position; `Ok(None)` of a key that is no position.
///
/// PostgreSQL and MySQL each read a whole number written out as a 1-based position in the select
/// list, in parentheses as well (`GROUP BY (1)`: each parser drops them before it looks), and
/// group by the item there. So the key is the item's expression, which it lowers to, and which it
/// is written as wherever the item is matched with it. Anything else is an expression, a constant
/// one for `GROUP BY 2 - 1`.
///
/// Refused, as each server answers it:
///
/// * a position at or after a `*` of the select list, which counts the columns `*` expands to;
/// * a position past the end of the list, 0 or below, or of an item with an aggregate in it
///   (PostgreSQL: aggregate functions are not allowed in GROUP BY; MySQL: ERROR 1056): errors;
/// * in PostgreSQL, a constant that is no position ([`key_position`]): an error.
fn group_position<'a>(fns: &Fns, s: &'a Select, e: &Expr) -> Result<Option<&'a Expr>> {
    let Some(n) = key_position(e, "GROUP BY")? else { return Ok(None) };
    let Some(i) = usize::try_from(n - 1).ok().filter(|&i| i < s.projection.len()) else {
        return Err(schema(format!("GROUP BY position {n} is not in the select list")));
    };
    let star = || unsupported(format!("GROUP BY position {n} at or after a * of the select list"));
    if s.projection[..i].iter().any(|it| item_expr(it).is_none()) {
        return Err(star());
    }
    let Some(item) = item_expr(&s.projection[i]) else { return Err(star()) };
    if contains_agg(fns, item) {
        return Err(schema(format!("GROUP BY position {n}, of an item with an aggregate in it")));
    }
    Ok(Some(item))
}

/// The position in the select list that a key of `clause` (`GROUP BY`, `ORDER BY`, `DISTINCT ON`)
/// is, 1-based and not yet held to the list's length; `None` of a key that is no position.
///
/// * PostgreSQL reads an integer constant as a position, and rejects every other constant written
///   alone (ERROR 42601, "non-integer constant in GROUP BY"). An integer constant is a literal of
///   32 bits, decimal, `0x`, `0o` or `0b`, with `_` between its digits, through parentheses and
///   under as many `-` as there are: its grammar folds a `-` into the constant, so `-(-1)` is the
///   position 1 and `-1` the position -1, an error. Another number (`1.5`, `2147483648`, a
///   `numeric` to its lexer, with or without `-`), a string, `NULL` or a boolean is a non-integer
///   constant; `+1`, `1::int` and `-'a'` are expressions.
/// * MySQL reads an integer written in decimal digits, below 2^64, as a position, in parentheses
///   too, and any other value as a constant: `-1`, `-(-1)`, `1.5`, `0x1`, `18446744073709551616`.
///   A `+` before a value it drops, and the reader refuses it (`mysql::read`). It reads the
///   position modulo 2^32 (on the reference server `GROUP BY 4294967297` is `GROUP BY 1`, and
///   `4294967296` ERROR 1054), which is not followed: one of 2^32 or more is refused.
pub(crate) fn key_position(e: &Expr, clause: &str) -> Result<Option<i128>> {
    use crate::casts::unwrap_nested;

    /// The value of a PostgreSQL number `e`, under the `-`s before it: `Some(None)` of one that is
    /// no integer of 32 bits as its lexer reads one.
    fn pg_integer(e: &Expr) -> Option<Option<i128>> {
        match unwrap_nested(e) {
            Expr::Value(v) => match &v.value {
                SqlValue::Number(n, _) => {
                    let n = n.replace('_', "");
                    let (digits, radix) = match n.get(..2).map(str::to_ascii_lowercase).as_deref() {
                        Some("0x") => (&n[2..], 16),
                        Some("0o") => (&n[2..], 8),
                        Some("0b") => (&n[2..], 2),
                        _ => (n.as_str(), 10),
                    };
                    let digit = |c: char| c.is_digit(radix);
                    Some(
                        (!digits.is_empty() && digits.chars().all(digit))
                            .then(|| i128::from_str_radix(digits, radix).ok())
                            .flatten()
                            .filter(|&v| v <= i128::from(i32::MAX)),
                    )
                }
                _ => None,
            },
            Expr::UnaryOp { op: UnaryOperator::Minus, expr } => pg_integer(expr).map(|v| v.map(|v| -v)),
            _ => None,
        }
    }

    if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }) {
        let n = match unwrap_nested(e) {
            Expr::Value(v) => match &v.value {
                SqlValue::Number(n, _) if n.bytes().all(|c| c.is_ascii_digit()) => n.parse::<u64>().ok(),
                _ => None,
            },
            _ => None,
        };
        if n.is_some_and(|n| n > u64::from(u32::MAX)) {
            return Err(unsupported(format!(
                "in the MySQL dialect, the {clause} position {e}, of 32 bits or more: MySQL reads it modulo 2^32"
            )));
        }
        return Ok(n.map(i128::from));
    }
    match pg_integer(e) {
        Some(Some(n)) => Ok(Some(n)),
        Some(None) => Err(schema(format!("{clause} position {e}, a non-integer constant"))),
        None => match unwrap_nested(e) {
            Expr::Value(v) if !matches!(v.value, SqlValue::Placeholder(_)) => {
                Err(schema(format!("non-integer constant {e} in {clause}")))
            }
            _ => Ok(None),
        },
    }
}

/// The select items MySQL finds by the bare name `name` in `GROUP BY`, `HAVING` and `ORDER BY`, with
/// their positions: each that goes by it, an item by its alias, a column with none by the column's
/// name (`find_item_in_list`). A column with an alias of another name it finds by the column's
/// name only where nothing goes by the name, and that is the column the name reads anyway.
fn answering_items<'a>(s: &'a Select, name: &str) -> Vec<(usize, &'a Expr)> {
    s.projection
        .iter()
        .enumerate()
        .filter_map(|(i, it)| match it {
            SelectItem::ExprWithAlias { expr, alias } if fold_name(alias) == name => Some((i, expr)),
            SelectItem::UnnamedExpr(x) if column_name(x).is_some_and(|(_, n)| n == name) => Some((i, x)),
            _ => None,
        })
        .collect()
}

/// In the MySQL dialect, what a bare name of `HAVING` reads where it is a select alias: the name,
/// and the position of the item it reads, or `None` where the lowering does not follow MySQL's
/// choice. A name not here is read as a column ([`mysql_having_names`]).
///
/// MySQL looks a bare name of `HAVING`, outside an aggregate, up among the select items, by the
/// name each goes by ([`answering_items`]), and among the `GROUP BY` keys that are columns, by the
/// column's name (`resolve_ref_in_select_and_group`):
///
/// * one item answers and no key: the item, an alias read before a column of the query's tables
///   of that name (`SELECT b AS a … GROUP BY b HAVING a > 0` reads `b`, whatever column `a` the
///   table has);
/// * a key answers that is a column of this query's tables, written by its name: the column, and
///   where an item answers too and is another expression, MySQL warns and reads the column. The name
///   is not mapped, so it is read as the column it is;
/// * two items answer: an error unless they are one column (ERROR 1052), `None`;
/// * a key answers by its position, or by another alias of an item that is a column of the name, or
///   is a column of a query around: `None`.
///
/// A `GROUP BY` key of the name that no column has is the alias itself, which groups by the item,
/// and the item is what the name reads. The reader lets a select alias through in `HAVING` only
/// outside aggregates and subqueries (`mysql::refuse_having_alias`), so only there is one read.
fn mysql_having_aliases(scope: &Scope, fns: &Fns, s: &Select) -> Result<HashMap<String, Option<usize>>> {
    let keys = group_by_exprs(s)?;
    let mut map = HashMap::new();
    for it in &s.projection {
        let SelectItem::ExprWithAlias { expr, alias } = it else { continue };
        let name = fold_name(alias);
        // The column of that name under its own name, which reads as that column either way; the
        // reader's mark for an item MySQL names by its text; a name already seen.
        if name == crate::mysql::NO_NAME
            || column_name(expr).is_some_and(|(_, n)| n == name)
            || map.contains_key(&name)
        {
            continue;
        }
        let (mut column_key, mut other_key) = (false, false);
        let names_column = |x: &Expr| column_name(x).is_some_and(|(_, n)| n == name);
        for k in &keys {
            if let Some(item) = group_position(fns, s, k)? {
                other_key |= names_column(item);
                continue;
            }
            let Some((qual, n)) = column_name(k) else { continue };
            // A key that is another select alias, of an item that is a column of the name, is that
            // column to MySQL, as a position of the item is: `SELECT team AS t, count(*) AS team …
            // GROUP BY t HAVING team > 1` reads `staff.team`.
            let own_column = matches!(scope.try_resolve(None, &n), Ok(Some((level, _))) if own_level(scope, level));
            if qual.is_none() && n != name && !own_column {
                other_key |= answering_items(s, &n).into_iter().any(|(_, x)| names_column(x));
                continue;
            }
            if n != name {
                continue;
            }
            match scope.try_resolve(qual.as_deref(), &n) {
                Ok(Some((level, _))) if own_level(scope, level) => column_key = true,
                Ok(None) if qual.is_none() => {}
                _ => other_key = true,
            }
        }
        let answering = answering_items(s, &name);
        let read = match answering.as_slice() {
            [(i, _)] if !other_key && !column_key => Some(*i),
            [_] if !other_key => continue,
            _ => None,
        };
        map.insert(name, read);
    }
    Ok(map)
}

/// Whether `level` is a column of one of this query's own `FROM` items.
fn own_level(scope: &Scope, level: usize) -> bool {
    scope.inner().iter().any(|b| level >= b.offset && level < b.offset + b.cols.len())
}

/// A plain column reference, as the qualifier and the name [`Scope::try_resolve`] takes.
fn column_name(e: &Expr) -> Option<(Option<String>, String)> {
    match e {
        Expr::Nested(x) => column_name(x),
        Expr::Identifier(id) => Some((None, fold_name(id))),
        Expr::CompoundIdentifier(parts) => match parts.as_slice() {
            [q, c] => Some((Some(fold_name(q)), fold_name(c))),
            _ => None,
        },
        _ => None,
    }
}

/// In the MySQL dialect: refuse a column of this query that its `HAVING` names where MySQL would
/// not read that column there.
///
/// MySQL looks a name of `HAVING` up among the select items, then among the `GROUP BY` keys, then
/// in the queries around, and never among the columns of the query's own tables. In
///
/// ```text
/// SELECT id FROM t WHERE b IN (SELECT v.id FROM v GROUP BY v.id HAVING a > 0)
/// ```
///
/// the `a` is `t.a` where `t` has one, and an error where it has none, though `v` has an `a`, which
/// its key `v.id` determines. The lowering reads the name as Postgres does: off `v` first. The two
/// agree where the column the lowering reads is the one column, of that name, among the select
/// items and the `GROUP BY` keys: then MySQL finds it there, and finds nothing else. Any other
/// column of this query named in `HAVING` is refused. One named inside an aggregate of this query
/// is read off the tables by both. A select alias, as `aliases` maps it ([`mysql_having_aliases`]),
/// is read as the item and is not held to this.
///
/// One named inside a subquery of `HAVING` is the subquery's own where a table of its own `FROM`
/// has it (or, qualified, is the table it names), to MySQL as to the lowering, which reads the
/// innermost query's first. That is known of a subquery whose `FROM` is tables the catalog declares
/// and nothing else; a name inside any other is held to the same rule as one outside, wherever this
/// query has a column that answers to it.
fn mysql_having_names(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    s: &Select,
    h: &Expr,
    aliases: &HashMap<String, Option<usize>>,
) -> Result<()> {
    use sqlparser::ast::{Visit, Visitor};
    use std::collections::BTreeSet;

    /// The names of the columns a query's own `FROM` holds, and of its tables as a qualifier
    /// names them, where every item of that `FROM` is a table the catalog declares the columns of.
    type Own = Option<(BTreeSet<String>, BTreeSet<String>)>;
    fn own_names(cat: &Catalog, q: &Query) -> Own {
        let SetExpr::Select(s) = q.body.as_ref() else { return None };
        let (mut cols, mut tables) = (BTreeSet::new(), BTreeSet::new());
        for from in &s.from {
            for factor in std::iter::once(&from.relation).chain(from.joins.iter().map(|j| &j.relation)) {
                let TableFactor::Table { name, alias, args: None, .. } = factor else { return None };
                let table = &cat.tables[cat.find_name(name)?];
                cols.extend(table.cols.iter().map(|(c, _)| c.clone()));
                let named = match alias {
                    Some(a) if a.columns.is_empty() => fold_name(&a.name),
                    Some(_) => return None,
                    None => fold_name(name.0.last()?.as_ident()?),
                };
                tables.insert(named);
            }
        }
        Some((cols, tables))
    }

    // The column each select item and each key is, under the name it is a column by. `None` is a
    // name that does not resolve, which then anchors nothing.
    let mut anchors: HashMap<String, BTreeSet<Option<usize>>> = HashMap::new();
    for e in s.projection.iter().filter_map(item_expr).chain(group_by_exprs(s)?) {
        if let Some((qual, name)) = column_name(e) {
            let level = scope.try_resolve(qual.as_deref(), &name).ok().flatten().map(|(level, _)| level);
            anchors.entry(name).or_default().insert(level);
        }
    }

    struct Names<'a> {
        cat: &'a Catalog,
        scope: &'a Scope,
        fns: &'a Fns,
        anchors: HashMap<String, BTreeSet<Option<usize>>>,
        aliases: &'a HashMap<String, Option<usize>>,
        /// The subqueries the walk is inside, innermost last, each with what [`own_names`] knows
        /// of it; and how many aggregates of this query it is inside.
        queries: Vec<Own>,
        aggregates: usize,
    }
    impl Visitor for Names<'_> {
        type Break = String;

        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<String> {
            self.queries.push(own_names(self.cat, q));
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<String> {
            self.queries.pop();
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<String> {
            if self.queries.is_empty() && is_agg_call(self.fns, e) {
                self.aggregates += 1;
            }
            let (Expr::Identifier(_) | Expr::CompoundIdentifier(_)) = e else { return ControlFlow::Continue(()) };
            let Some((qual, name)) = column_name(e) else { return ControlFlow::Continue(()) };
            if self.queries.is_empty() && (self.aggregates > 0 || (qual.is_none() && self.aliases.contains_key(&name))) {
                return ControlFlow::Continue(());
            }
            // A subquery's own column, innermost first, as far as the subqueries are known.
            for own in self.queries.iter().rev() {
                let Some((cols, tables)) = own else { break };
                let mine = match &qual {
                    None => cols.contains(&name),
                    Some(q) => tables.contains(q),
                };
                if mine {
                    return ControlFlow::Continue(());
                }
            }
            // A name that does not resolve here is the lowering's to refuse, or a subquery's own.
            let Ok(Some((level, _))) = self.scope.try_resolve(qual.as_deref(), &name) else {
                return ControlFlow::Continue(());
            };
            if !own_level(self.scope, level) {
                return ControlFlow::Continue(());
            }
            match self.anchors.get(&name) {
                Some(found) if found.len() == 1 && found.contains(&Some(level)) => ControlFlow::Continue(()),
                _ => ControlFlow::Break(name),
            }
        }
        fn post_visit_expr(&mut self, e: &Expr) -> ControlFlow<String> {
            if self.queries.is_empty() && is_agg_call(self.fns, e) {
                self.aggregates -= 1;
            }
            ControlFlow::Continue(())
        }
    }
    match h.visit(&mut Names { cat, scope, fns, anchors, aliases, queries: Vec::new(), aggregates: 0 }) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(name) => Err(unsupported(format!(
            "in the MySQL dialect, HAVING names the column {name}, which is not the one column of that name among \
             the select items and the GROUP BY keys: MySQL looks a name of HAVING up there and in the queries \
             around, and not among the columns of the query's own tables"
        ))),
    }
}

/// Lower a grouped select over its FROM relation `rel`. `order` is its query's `ORDER BY`, which
/// the MySQL dialect reads here ([`mysql_grouped_order`]); the `Sort`, where there is one, is
/// [`apply_pagination`]'s.
fn lower_aggregate(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    rel: Value,
    s: &Select,
    order: Option<&OrderBy>,
) -> Result<(Value, OutCols)> {
    let aliases = match (crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }), &s.having) {
        (true, Some(h)) => {
            let aliases = mysql_having_aliases(scope, fns, s)?;
            mysql_having_names(cat, scope, fns, s, h, &aliases)?;
            aliases
        }
        _ => HashMap::new(),
    };
    let keys = group_by_exprs(s)?;
    let lowered = keys
        .iter()
        .map(|e| lower_group_key(cat, scope, fns, s, e))
        .collect::<Result<Vec<_>>>()?;
    let mut key_vals: Vec<Value> = lowered.iter().map(|(v, _)| v.clone()).collect();
    // In the MySQL dialect a key is matched as written, and a column is grouped by where the key
    // is the column as written: MySQL reads a dependence off nothing else.
    let mysql = crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false });
    // A key written out, and not a position or an alias, MySQL may read as a select item.
    if mysql {
        for (e, (_, written)) in keys.iter().zip(&lowered) {
            if std::ptr::eq(*e, *written) {
                mysql_key_items_agree(cat, scope, fns, s, e)?;
            }
        }
    }
    let mut key_spelled: Vec<_> = lowered.iter().map(|(_, e)| mysql.then(|| mysql_spelling(e))).collect();
    let columns: Vec<bool> = lowered.iter().map(|(_, e)| !mysql || is_column_ref(e)).collect();
    let key_whole = columns.iter().map(|column| !column).collect();
    let key_exprs = lowered.iter().map(|(_, e)| *e).collect();
    // Must happen before `m` is read: the aggregate-result levels are numbered from the end of the
    // key list, so a key appended later would shift every one of them.
    let grouped = extend_with_determined(cat, scope, fns, s, &mut key_vals, &columns, &aliases);
    key_spelled.resize(key_vals.len(), None);
    let m = key_vals.len();
    // With no `GROUP BY` the rows are one group, and a column `WHERE` holds to one value is one
    // value in it. Of no row SQLite makes a group all the same, so the column is no key. There it
    // gives NULL for a column of a table this select names in its `FROM`, and something else for
    // the others: a column of a query in `FROM` is the expression that query computes, read over
    // NULLs (`7` is 7, `COALESCE(n, 7)` is 7), and a column of a query around keeps its value.
    let sqlite = crate::dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true });
    let mut one_valued = if sqlite && key_vals.is_empty() { determined(cat, scope, s, &[]) } else { Vec::new() };
    one_valued.retain(|&level| {
        scope.binds[..scope.inner_count]
            .iter()
            .any(|b| b.table.is_some() && level >= b.offset && level < b.offset + b.cols.len())
    });
    let mut ag = AggCtx {
        cat,
        scope,
        fns,
        key_vals: key_vals.clone(),
        key_spelled,
        key_exprs,
        key_whole,
        m,
        preproj: key_vals.clone(),
        funcs: Vec::new(),
        aliases: HashMap::new(),
        items: Vec::new(),
        one_valued,
    };

    // Lower SELECT items and HAVING over the post-aggregation scope (both may introduce aggregates).
    let mut out_cols: OutCols = Vec::new();
    let mut targets: Vec<Value> = Vec::new();
    for (idx, it) in s.projection.iter().enumerate() {
        let e = item_expr(it).ok_or_else(|| unsupported(format!("aggregate projection item {it:?}")))?;
        let v = ag.lower_whole(e)?;
        let name = match it {
            SelectItem::ExprWithAlias { alias, .. } => fold_name(alias),
            _ => expr_name(e, idx),
        };
        out_cols.push((name, ty_of(&v)));
        targets.push(v);
    }
    // `HAVING` reads an alias as the item, in MySQL; the select list reads none.
    ag.aliases = aliases;
    ag.items = targets.clone();
    let having = match &s.having {
        Some(h) => Some(coerce_bool(ag.lower_post(h)?)),
        None => None,
    };
    if let (true, Some(order)) = (mysql, order) {
        mysql_grouped_order(&ag, s, order, &out_cols, &grouped)?;
    }

    // Build Group over the pre-projection (keys ++ aggregate args).
    let source = if ag.preproj.is_empty() {
        rel
    } else {
        json!({ "project": { "target": ag.preproj, "source": rel } })
    };
    let gkeys: Vec<Value> = key_vals
        .iter()
        .enumerate()
        .map(|(i, v)| json!({ "column": scope.base + i, "type": ty_of(v) }))
        .collect();
    let mut result = json!({ "group": { "keys": gkeys, "function": ag.funcs, "source": source } });

    if let Some(cond) = having {
        result = json!({ "filter": { "condition": cond, "source": result } });
    }

    // Elide the top projection when SELECT is exactly the group output in order (matches Calcite).
    let n_out = m + result_group_func_count(&result);
    let is_identity = targets.len() == n_out
        && targets.iter().enumerate().all(|(i, t)| {
            t.get("column").and_then(|c| c.as_u64()) == Some((scope.base + i) as u64)
                && t.get("operand").is_none()
        });
    if !is_identity {
        result = json!({ "project": { "target": targets, "source": result } });
    }
    Ok((result, out_cols))
}

/// Number of aggregate functions in a group / filter(group) result (for the identity-projection check).
fn result_group_func_count(v: &Value) -> usize {
    let g = v.get("group").or_else(|| v.get("filter").and_then(|f| f.get("source")).and_then(|s| s.get("group")));
    g.and_then(|g| g.get("function")).and_then(|f| f.as_array()).map(|a| a.len()).unwrap_or(0)
}

/// Apply a unary operator to an already-lowered operand. `NOT` is [`not_bool`]'s, as in a
/// predicate, so `NOT (a = 1)` is `a <> 1` in a select list too.
fn unary(op: &UnaryOperator, inner: Value) -> Result<Value> {
    match op {
        UnaryOperator::Plus => Ok(inner),
        UnaryOperator::Minus => {
            // SQLite's negative, a float past 64 bits.
            if let Some(v) = crate::sqlite::negation(&inner) {
                return Ok(v);
            }
            let ty = ty_of(&inner);
            Ok(json!({ "operator": "-", "operand": [inner], "type": ty }))
        }
        UnaryOperator::Not => Ok(not_bool(coerce_bool(inner))),
        other => Err(unsupported(format!("unary op {other:?}"))),
    }
}

/// `left op right` for a comparison operator. An operand may name `C` or `POSIX` with `COLLATE`,
/// which decides this comparison's collation and nothing else; an order comparison of two strings
/// is native only under such a collation, and the uninterpreted predicate for its collation under
/// any other ([`crate::collation`]).
fn lower_comparison(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    op: &BinaryOperator,
    left: &Expr,
    right: &Expr,
) -> Result<Value> {
    let (left, lc) = crate::collation::strip(left)?;
    let (right, rc) = crate::collation::strip(right)?;
    let l = lower_expr(cat, scope, fns, left)?;
    let r = lower_expr(cat, scope, fns, right)?;
    let (opstr, _) = binop(op, &l, &r)?;
    crate::collation::compare(&opstr, l, r, |a, b| {
        crate::collation::comparison(cat, scope, lc || rc, &[(left, a), (right, b)])
    })
}

/// The type of `SUBSTRING` or `TRIM` over `x`. Postgres has each for `text` and for `bytea`, and the
/// result is of the argument's type; typed VARCHAR whatever the argument, a `bytea` came out a
/// string. An opaque type stands for `bytea`, and for any type the frontend does not know, which it
/// reads the same way: the result is of the argument's kind ([`crate::equality`]). Over any other
/// type Postgres has no such function, so the call is refused.
fn string_function_type(what: &str, x: &Value) -> Result<String> {
    let t = ty_of(x);
    if t == "VARCHAR" || is_opaque(&t) {
        Ok(t)
    } else {
        Err(unsupported(format!("{what} over a value of type {t}")))
    }
}

/// Lower a scalar expression to an `Expr` Value.
fn lower_expr(cat: &Catalog, scope: &Scope, fns: &Fns, e: &Expr) -> Result<Value> {
    match e {
        Expr::Nested(inner) => lower_expr(cat, scope, fns, inner),
        Expr::Identifier(id) => col_ref(scope, None, &fold_name(id)),
        Expr::CompoundIdentifier(parts) => {
            let col = fold_name(parts.last().unwrap());
            let qual = (parts.len() >= 2).then(|| fold_name(&parts[parts.len() - 2]));
            col_ref(scope, qual.as_deref(), &col)
        }
        Expr::Value(v) => lower_value(&v.value),
        Expr::Function(f) => {
            // NULL of a grouping column's type, for a grouping set that leaves it out ([`NULL_OF`]).
            if let Some(x) = null_of_arg(f) {
                let v = lower_expr(cat, scope, fns, x)?;
                return Ok(typed_null(&ty_of(&v)));
            }
            if f.over.is_some() {
                return Err(unsupported("window function (OVER)"));
            }
            // SOUNDNESS GUARD: an aggregate reaching the scalar path would be lowered as a per-row
            // function, quietly turning one output row into one row per input row. `contains_agg`
            // routes aggregates to the Group path before we get here, so anything still arriving is
            // a case it does not model (e.g. an aggregate in WHERE, or nested in a form it does not
            // walk) and must be refused rather than mis-lowered.
            if is_agg_call(fns, e) {
                let name = obj_name(&f.name).to_uppercase();
                return Err(unsupported(format!("aggregate {name} in scalar position")));
            }
            let (name, bare) = fn_names(f);
            // SOUNDNESS GUARD: every refusal the call's name decides.
            reject_call_by_name(&name, &bare)?;
            let args = scalar_args(f, &name)?;
            let operand = args.iter().map(|e| lower_expr(cat, scope, fns, e)).collect::<Result<Vec<_>>>()?;
            // MySQL's dates, which have names and types of their own in the plan, and its `ROUND`,
            // which reads a quotient written in the call by the digits MySQL keeps of it.
            if let Some(v) = crate::mysql::date_call(&name, &operand) {
                return v;
            }
            if let Some(v) = crate::mysql::round_call(&name, &args, &operand) {
                return v;
            }
            // SQLite's conversions between numbers, its `ABS` and its `ROUND`.
            if let Some(v) = crate::sqlite::call(&name, &operand) {
                return Ok(v);
            }
            let ret = crate::equality::call_type(&name, &operand, fn_ret(fns, &name, &bare));
            let operand = if crate::equality::returns_an_argument(&name) {
                coerce_select_args(&name, operand, &ret)?
            } else {
                operand
            };
            Ok(json!({ "operator": name, "operand": operand, "type": ret }))
        }
        // Row-constructor comparison: `(a, b) = (x, y)`. The standard defines row `=` as the
        // conjunction of the pairwise comparisons, three-valued logic included — true iff every
        // pair is true, false iff some pair is false, unknown otherwise — which is exactly what
        // `AND` over the pairwise `=` yields. Row `<>` is defined as the negation of row `=`, so it
        // is the same expansion under a `NOT`. The ordering comparisons are lexicographic rather
        // than pairwise ([`row_order`]).
        Expr::BinaryOp { left, op, right }
            if matches!(**left, Expr::Tuple(_)) || matches!(**right, Expr::Tuple(_)) =>
        {
            let (le, re) = two_rows(left, right)?;
            let negated = match op {
                BinaryOperator::Eq => false,
                BinaryOperator::NotEq => true,
                BinaryOperator::Lt | BinaryOperator::LtEq | BinaryOperator::Gt | BinaryOperator::GtEq => {
                    return row_order(cat, scope, fns, op, le, re);
                }
                other => return Err(unsupported(format!("row comparison with {other:?}"))),
            };
            let ls: Vec<Value> =
                le.iter().map(|x| lower_expr(cat, scope, fns, x)).collect::<Result<_>>()?;
            let m = row_match(&ls, re, cat, scope, fns)?;
            Ok(if negated { not_bool(m) } else { m })
        }
        Expr::BinaryOp { left, op, right } if matches!(op, BinaryOperator::And | BinaryOperator::Or) => {
            let parts = chain_operands(left, op, right, |_| Ok(false))?;
            let parts =
                parts.into_iter().map(|x| Ok(coerce_bool(lower_expr(cat, scope, fns, x)?))).collect::<Result<_>>()?;
            Ok(connective(op, parts))
        }
        Expr::BinaryOp { left, op, right } => {
            use BinaryOperator::*;
            if matches!(op, Eq | NotEq | Lt | Gt | LtEq | GtEq) {
                return lower_comparison(cat, scope, fns, op, left, right);
            }
            let l = lower_expr(cat, scope, fns, left)?;
            let r = lower_expr(cat, scope, fns, right)?;
            let (opstr, ty) = binop(op, &l, &r)?;
            Ok(make_arith(&opstr, l, r, &ty))
        }
        Expr::UnaryOp { op, expr } => {
            let inner = lower_expr(cat, scope, fns, expr)?;
            unary(op, inner)
        }
        Expr::IsNull(inner) => {
            Ok(json!({ "operator": "IS NULL", "operand": [lower_expr(cat, scope, fns, inner)?], "type": "BOOLEAN" }))
        }
        Expr::IsNotNull(inner) => {
            Ok(json!({ "operator": "IS NOT NULL", "operand": [lower_expr(cat, scope, fns, inner)?], "type": "BOOLEAN" }))
        }
        // The three-valued `IS <truth value>` tests. The prover interprets `IS TRUE` as "this
        // expression evaluates to true" and `IS NOT TRUE` as its complement (so NULL satisfies
        // `IS NOT TRUE`), which is exactly SQL. The other four are not interpreted natively but
        // are definable from the two that are, without losing the NULL case:
        //   `x IS FALSE`       == `(NOT x) IS TRUE`      (NOT NULL is NULL, so NULL fails both)
        //   `x IS NOT FALSE`   == `(NOT x) IS NOT TRUE`
        //   `x IS UNKNOWN`     == `x IS NULL`            (UNKNOWN *is* the NULL boolean)
        //   `x IS NOT UNKNOWN` == `x IS NOT NULL`
        Expr::IsTrue(i) | Expr::IsNotTrue(i) | Expr::IsFalse(i) | Expr::IsNotFalse(i) => {
            let v = coerce_bool(lower_expr(cat, scope, fns, i)?);
            let (negate_operand, op) = match e {
                Expr::IsTrue(_) => (false, "IS TRUE"),
                Expr::IsNotTrue(_) => (false, "IS NOT TRUE"),
                Expr::IsFalse(_) => (true, "IS TRUE"),
                _ => (true, "IS NOT TRUE"),
            };
            let v = if negate_operand { not_bool(v) } else { v };
            Ok(json!({ "operator": op, "operand": [v], "type": "BOOLEAN" }))
        }
        Expr::IsUnknown(i) => {
            Ok(json!({ "operator": "IS NULL", "operand": [lower_expr(cat, scope, fns, i)?], "type": "BOOLEAN" }))
        }
        Expr::IsNotUnknown(i) => {
            Ok(json!({ "operator": "IS NOT NULL", "operand": [lower_expr(cat, scope, fns, i)?], "type": "BOOLEAN" }))
        }
        // `(a, b) IS DISTINCT FROM (x, y)`: Postgres reads it as some field being distinct from
        // its partner, `a IS DISTINCT FROM x OR b IS DISTINCT FROM y`, and `IS NOT DISTINCT FROM`
        // as its negation, every field not distinct from its partner. Each is TRUE or FALSE, never
        // NULL, as it is of two scalars: `(1, NULL)` is not distinct from `(1, NULL)`. A row
        // against anything else, `(a, b) IS NOT DISTINCT FROM NULL` say, is a row read as one
        // value, which the arm below refuses (#323).
        Expr::IsDistinctFrom(a, b) | Expr::IsNotDistinctFrom(a, b)
            if matches!(**a, Expr::Tuple(_)) && matches!(**b, Expr::Tuple(_)) =>
        {
            let (le, re) = two_rows(a, b)?;
            let (op, join) = match e {
                Expr::IsDistinctFrom(..) => ("IS DISTINCT FROM", "OR"),
                _ => ("IS NOT DISTINCT FROM", "AND"),
            };
            let fields = le.iter().zip(re).map(|(l, r)| {
                Ok(make_cmp(op, lower_expr(cat, scope, fns, l)?, lower_expr(cat, scope, fns, r)?))
            });
            Ok(json!({ "operator": join, "operand": fields.collect::<Result<Vec<Value>>>()?, "type": "BOOLEAN" }))
        }
        Expr::IsDistinctFrom(a, b) => {
            Ok(make_cmp("IS DISTINCT FROM", lower_expr(cat, scope, fns, a)?, lower_expr(cat, scope, fns, b)?))
        }
        Expr::IsNotDistinctFrom(a, b) => {
            Ok(make_cmp("IS NOT DISTINCT FROM", lower_expr(cat, scope, fns, a)?, lower_expr(cat, scope, fns, b)?))
        }
        // x IN (a, b, ...) -> OR(x = a, ...);  (l1,l2) IN ((a1,a2),...) -> OR(AND(l1=a1, l2=a2), ...)
        // `GLOBAL IN` (ClickHouse) and `IN UNNEST`/`IN <table>` are not Postgres's, and are refused
        // by the catch-all below, as 0.63's separate variants for them were.
        Expr::In { expr, target: InTarget::List(list), negated, global: false } => {
            let join = if *negated { "AND" } else { "OR" };
            let cmp = if *negated { "<>" } else { "=" };
            let mut terms: Vec<Value> = Vec::new();
            if let Expr::Tuple(lhs_elems) = expr.as_ref() {
                let ls: Vec<Value> =
                    lhs_elems.iter().map(|e| lower_expr(cat, scope, fns, e)).collect::<Result<Vec<_>>>()?;
                for item in list {
                    let mut bare = item;
                    while let Expr::Nested(inner) = bare {
                        bare = inner;
                    }
                    let relems = match bare {
                        Expr::Tuple(r) => r,
                        // A parameter standing for a whole row is a composite value, and Postgres
                        // compares a row with a composite value under record semantics, where two
                        // NULL fields are equal -- not field by field as against a row constructor.
                        // So the item is one opaque predicate over the row and the value, never
                        // expanded into per-field comparisons.
                        p if crate::infer::param_index(p).is_some() => {
                            let mut operand = ls.clone();
                            operand.push(lower_expr(cat, scope, fns, p)?);
                            let m = json!({
                                "operator": format!("q_row_eq_{}", ls.len()), "operand": operand, "type": "BOOLEAN",
                            });
                            terms.push(if *negated { not_bool(m) } else { m });
                            continue;
                        }
                        _ => return Err(unsupported("row IN list item that is neither a row nor a parameter")),
                    };
                    // Postgres rejects rows of two widths, as it does in a row comparison.
                    if relems.len() != ls.len() {
                        return Err(schema("row IN arity mismatch"));
                    }
                    let m = row_match(&ls, relems, cat, scope, fns)?;
                    terms.push(if *negated { not_bool(m) } else { m });
                }
            } else {
                let lhs = lower_expr(cat, scope, fns, expr)?;
                let items = list.iter().map(|item| lower_expr(cat, scope, fns, item)).collect::<Result<Vec<_>>>()?;
                crate::mysql::compared_together(&lhs, &items.iter().collect::<Vec<_>>(), false)?;
                for item in items {
                    terms.push(make_cmp(cmp, lhs.clone(), item));
                }
            }
            Ok(if terms.len() == 1 {
                terms.into_iter().next().unwrap()
            } else {
                json!({ "operator": join, "operand": terms, "type": "BOOLEAN" })
            })
        }
        Expr::Case { operand, conditions, else_result, .. } => {
            let mut ops: Vec<Value> = Vec::new();
            for w in conditions {
                let cond = match operand {
                    Some(scrut) => {
                        let (scrut, when) =
                            (lower_expr(cat, scope, fns, scrut)?, lower_expr(cat, scope, fns, &w.condition)?);
                        crate::mysql::compared_together(&scrut, &[&when], true)?;
                        make_cmp("=", scrut, when)
                    }
                    None => lower_expr(cat, scope, fns, &w.condition)?,
                };
                ops.push(cond);
                ops.push(lower_expr(cat, scope, fns, &w.result)?);
            }
            let else_v = match else_result {
                Some(e) => lower_expr(cat, scope, fns, e)?,
                None => json!({ "operator": "NULL", "operand": [], "type": "INTEGER" }),
            };
            ops.push(else_v);
            Ok(make_case(ops))
        }
        // LIKE, ILIKE and SIMILAR TO are uninterpreted boolean operators, kept distinct by name: the
        // prover has no rule for any of them, so it treats each as an uninterpreted function of its
        // arguments and never unifies one with another. `ESCAPE` and the Snowflake `LIKE ANY` form
        // change the matching semantics and are not modelled, so they are refused rather than dropped.
        Expr::Like { negated, expr, pattern, escape_char, any }
        | Expr::ILike { negated, expr, pattern, escape_char, any } => {
            let op = if matches!(e, Expr::ILike { .. }) { "ILIKE" } else { "LIKE" };
            if *any {
                return Err(unsupported(format!("{op} ANY")));
            }
            refuse_quantified_pattern(op, pattern)?;
            lower_match(cat, scope, fns, op, *negated, expr, pattern, escape_char.is_some())
        }
        Expr::SimilarTo { negated, expr, pattern, escape_char } => {
            refuse_quantified_pattern("SIMILAR TO", pattern)?;
            lower_match(cat, scope, fns, "SIMILAR TO", *negated, expr, pattern, escape_char.is_some())
        }
        // Postgres reads `e BETWEEN lo AND hi` as `e >= lo AND e <= hi`, and gives each of the two
        // comparisons its own collation: a `COLLATE` on `e` decides both, one on `lo` the first.
        Expr::Between { expr, negated, low, high } => {
            let (expr, ec) = crate::collation::strip(expr)?;
            let (low, lc) = crate::collation::strip(low)?;
            let (high, hc) = crate::collation::strip(high)?;
            let e = lower_expr(cat, scope, fns, expr)?;
            let lo = lower_expr(cat, scope, fns, low)?;
            let hi = lower_expr(cat, scope, fns, high)?;
            crate::mysql::compared_together(&e, &[&lo, &hi], false)?;
            let ge = crate::collation::compare(">=", e.clone(), lo, |a, b| {
                crate::collation::comparison(cat, scope, ec || lc, &[(expr, a), (low, b)])
            })?;
            let le = crate::collation::compare("<=", e, hi, |a, b| {
                crate::collation::comparison(cat, scope, ec || hc, &[(expr, a), (high, b)])
            })?;
            Ok(if *negated {
                json!({ "operator": "OR", "operand": [not_bool(ge), not_bool(le)], "type": "BOOLEAN" })
            } else {
                json!({ "operator": "AND", "operand": [ge, le], "type": "BOOLEAN" })
            })
        }
        Expr::Cast { expr, data_type, .. } => {
            Ok(lower_cast(lower_expr(cat, scope, fns, expr)?, data_type))
        }
        Expr::In { expr, target: InTarget::Subquery(subquery), negated, global: false } => {
            lower_in_subquery(cat, scope, fns, expr, subquery, *negated)
        }
        // `x = ANY(...)` / `x <> ALL(...)` -- see [`lower_quantified`], which also explains why the
        // other comparison operators are refused.
        Expr::AnyOp { left, compare_op, right, .. } => {
            lower_quantified(cat, scope, fns, left, compare_op, right, false)
        }
        Expr::AllOp { left, compare_op, right } => {
            lower_quantified(cat, scope, fns, left, compare_op, right, true)
        }
        Expr::Exists { subquery, negated } => {
            let sub = lower_query_ctx(cat, fns, subquery, &scope.binds)?.0;
            let v = json!({ "operator": "EXISTS", "operand": [], "query": sub, "type": "BOOLEAN" });
            Ok(if *negated { not_bool(v) } else { v })
        }
        // A scalar subquery: the value of the single column of its single row (NULL if it returns no
        // row). Emitted as `$SCALAR_QUERY` -- the spelling Calcite's parser uses for the same thing --
        // which the prover reads as a higher-order operator: an uninterpreted value keyed on the
        // *normalised* subquery relation and the outer row.
        //
        // Sound in both directions. Two of these collapse to one value exactly when their relations
        // normalise equal, and equal relations denote the same bag, hence the same scalar. Otherwise
        // they stay unrelated, so nothing is equated by accident. And because the value is a fresh
        // universally-quantified variable, a proof that holds for every value of it holds for the one
        // SQL actually produces -- which is why the missing 0-row/NULL and >1-row/error cases cost
        // completeness here rather than soundness.
        //
        // It is *more* conservative than `EXISTS`/`IN`, which the prover special-cases into
        // interpreted logic over the relation. This one lands on the generic memoised branch
        // (`normal.rs:790`), whose key includes the whole in-scope substitution vector -- so two sides
        // that differ only in the *order* of their bindings get distinct variables even where the
        // relations normalise equal. Commuting a join under a correlated scalar subquery is the
        // visible case: provable with `EXISTS`, not provable with this. Only ever loses proofs.
        Expr::Subquery(q) => {
            let (rel, cols) = lower_query_ctx(cat, fns, q, &scope.binds)?;
            if cols.len() != 1 {
                return Err(schema(format!(
                    "scalar subquery selects {} columns, expected 1",
                    cols.len()
                )));
            }
            let rel = first_row_as_extremum(cat, fns, q, &scope.binds, &rel, &cols[0].1).unwrap_or(rel);
            Ok(json!({
                "operator": "$SCALAR_QUERY", "operand": [], "query": rel, "type": cols[0].1
            }))
        }
        Expr::Array(arr) => {
            array_shape(arr)?;
            let elems = arr.elem.iter().map(|x| lower_expr(cat, scope, fns, x)).collect::<Result<Vec<_>>>()?;
            Ok(array_call(elems))
        }
        Expr::CompoundFieldAccess { root, access_chain } => {
            let mut operand = vec![lower_expr(cat, scope, fns, root)?];
            for i in subscript_indices(access_chain)? {
                operand.push(lower_expr(cat, scope, fns, i)?);
            }
            Ok(subscript_call(operand))
        }
        // `SUBSTRING(x FROM a FOR b)` and `TRIM(BOTH c FROM x)` have syntax of their own; they are
        // the strict functions `SUBSTRING` and `TRIM_BOTH`/`TRIM_LEADING`/`TRIM_TRAILING` over
        // their arguments, which the provers do not interpret, of their first argument's type
        // ([`string_function_type`]).
        //
        // `SUBSTRING` here is Postgres's position form, `substring(text, integer [, integer])`, and
        // only an argument typed INTEGER selects it. Postgres has a regular-expression form too,
        // `substring(text, text [, text])`, and resolves an argument of unknown type, a bare
        // parameter or a string literal, to it: `substring(s from $1)` is the match of the pattern
        // `$1`, and `substring(s from 'a' for '#')` the SQL99 form. An argument of any other type
        // (a `bigint`, a `numeric`) is an error. So an argument that is not INTEGER is refused. A
        // parameter typed INTEGER by inference is refused too ([`crate::param_types`]): Postgres
        // types it where it first meets it, which may be here, as a text.
        Expr::Substring { expr, substring_from, substring_for, .. } => {
            let mut operand = vec![lower_expr(cat, scope, fns, expr)?];
            operand.push(match substring_from {
                Some(f) => lower_expr(cat, scope, fns, f)?,
                // `SUBSTRING(x FOR n)` starts at the first character
                None => json!({ "operator": "1", "operand": [], "type": "INTEGER" }),
            });
            if let Some(n) = substring_for {
                operand.push(lower_expr(cat, scope, fns, n)?);
            }
            if let Some(a) = operand[1..].iter().find(|a| ty_of(a) != "INTEGER") {
                return Err(unsupported(format!(
                    "SUBSTRING with a position or length of type {}: Postgres has the position form \
                     over an integer only, and reads an untyped one as the pattern of its \
                     regular-expression form",
                    ty_of(a)
                )));
            }
            let ty = string_function_type("SUBSTRING", &operand[0])?;
            Ok(json!({ "operator": "SUBSTRING", "operand": operand, "type": ty }))
        }
        Expr::Trim { expr, trim_where, trim_what, trim_characters } => {
            if trim_characters.is_some() {
                return Err(unsupported("TRIM with a list of characters"));
            }
            let side = match trim_where {
                Some(sqlparser::ast::TrimWhereField::Leading) => "LEADING",
                Some(sqlparser::ast::TrimWhereField::Trailing) => "TRAILING",
                _ => "BOTH",
            };
            let mut operand = vec![lower_expr(cat, scope, fns, expr)?];
            operand.push(match trim_what {
                Some(w) => lower_expr(cat, scope, fns, w)?,
                None => string_literal(" "),
            });
            let ty = string_function_type("TRIM", &operand[0])?;
            Ok(json!({ "operator": format!("TRIM_{side}"), "operand": operand, "type": ty }))
        }
        // A row the query writes out, `(a, b)` or `ROW(a, b)`, anywhere but the comparisons above
        // that read it field by field. Its null tests, a `count` of it and a `COALESCE` over it do
        // not read it as a scalar is read (#323).
        Expr::Tuple(fields) => Err(unsupported(format!(
            "a row of {} fields where the frontend reads one value: it reads a row in a comparison \
             (`=`, `<>`, `<`, `<=`, `>`, `>=`, `IS [NOT] DISTINCT FROM`) and in IN against another \
             row, field by field, and nowhere else",
            fields.len()
        ))),
        other => Err(unsupported(format!("expr: {other:?}"))),
    }
}

/// Lower an expression in a boolean (predicate) context: recurse through AND/OR/NOT so every leaf is
/// lowered as a predicate, coercing non-boolean leaf operators to BOOLEAN.
fn lower_bool(cat: &Catalog, scope: &Scope, fns: &Fns, e: &Expr) -> Result<Value> {
    use BinaryOperator::{And, Or};
    match e {
        Expr::Nested(i) => lower_bool(cat, scope, fns, i),
        Expr::BinaryOp { left, op, right } if matches!(op, And | Or) => {
            let parts = chain_operands(left, op, right, |_| Ok(false))?;
            let parts = parts.into_iter().map(|x| lower_bool(cat, scope, fns, x)).collect::<Result<_>>()?;
            Ok(connective(op, parts))
        }
        Expr::UnaryOp { op: UnaryOperator::Not, expr } => Ok(not_bool(lower_bool(cat, scope, fns, expr)?)),
        _ => Ok(coerce_bool(lower_expr(cat, scope, fns, e)?)),
    }
}

/// The operands of the `AND` or `OR` chain that `left op right` heads, left to right, looking through
/// parentheses. `atomic` stops the descent at a node that is to be lowered whole.
///
/// Iterative on purpose: generated predicates run to hundreds of terms, a chain parses left-deep,
/// and recursing down it would cost a stack frame per term.
fn chain_operands<'e>(
    left: &'e Expr,
    op: &BinaryOperator,
    right: &'e Expr,
    mut atomic: impl FnMut(&Expr) -> Result<bool>,
) -> Result<Vec<&'e Expr>> {
    let mut out = Vec::new();
    let mut todo = vec![right, left];
    while let Some(e) = todo.pop() {
        if atomic(e)? {
            out.push(e);
            continue;
        }
        match e {
            Expr::Nested(i) => todo.push(i),
            Expr::BinaryOp { left, op: o, right } if o == op => todo.extend([&**right, &**left]),
            _ => out.push(e),
        }
    }
    Ok(out)
}

/// One n-ary `AND` or `OR` node over lowered operands, splicing in any operand that is itself a node
/// of the same operator.
///
/// Sound by associativity, which holds in three-valued logic. The IR stays as shallow as the
/// predicate is wide (the prover's case reader has a nesting limit), and a chain lowers like any of
/// its regroupings. Nothing is spliced across the two operators, and a `NOT` stays where it is.
fn connective(op: &BinaryOperator, operands: Vec<Value>) -> Value {
    let name = if matches!(op, BinaryOperator::And) { "AND" } else { "OR" };
    let mut flat = Vec::with_capacity(operands.len());
    for v in operands {
        match v {
            Value::Object(mut m)
                if m.get("operator").and_then(Value::as_str) == Some(name)
                    && m.get("operand").is_some_and(Value::is_array) =>
            {
                if let Some(Value::Array(a)) = m.remove("operand") {
                    flat.extend(a);
                }
            }
            v => flat.push(v),
        }
    }
    json!({ "operator": name, "operand": flat, "type": "BOOLEAN" })
}

/// `expr IN (subquery)`, and its negation. Non-correlated and correlated alike: the subquery sees
/// the current row scope as outer.
///
/// The left side may be a row constructor: `(a, b) IN (SELECT x, y FROM t)`. The prover handles that
/// natively — it zips the operands with the subquery's output columns and conjoins the equalities —
/// but it *asserts* the two have the same width, so a mismatch panics it. Check the arity here and
/// refuse instead.
///
/// Shared with [`lower_quantified`], because `x = ANY (SELECT ..)` is not merely equivalent to this,
/// it is the same predicate spelled differently — so it had better lower to the same IR.
fn lower_in_subquery(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    expr: &Expr,
    subquery: &Query,
    negated: bool,
) -> Result<Value> {
    let lhs: Vec<Value> = match expr {
        Expr::Tuple(elems) => {
            elems.iter().map(|x| lower_expr(cat, scope, fns, x)).collect::<Result<_>>()?
        }
        one => vec![lower_expr(cat, scope, fns, one)?],
    };
    let (sub, sub_cols) = lower_query_ctx(cat, fns, subquery, &scope.binds)?;
    if sub_cols.len() != lhs.len() {
        return Err(schema(format!(
            "IN subquery arity: {} column(s) on the left, {} selected",
            lhs.len(),
            sub_cols.len()
        )));
    }
    // The prover compares each left operand with the subquery's column as it stands, with no
    // coercion of its own, so a DATE against a TIMESTAMP column would compare two units. Where the
    // conversion belongs on the subquery's side, its column is converted instead.
    let (sub, sub_cols) = widen_in_subquery(&lhs, sub, sub_cols, Scope::outer_width(&scope.binds));
    let lhs: Vec<Value> = lhs
        .into_iter()
        .zip(&sub_cols)
        .enumerate()
        .map(|(i, (x, (_, t)))| {
            coerce_in_operand(x, t, &json!({ "subquery": &sub, "output": i }))
                .map_err(|m| unsupported(format!("IN subquery: {m}")))
        })
        .collect::<Result<_>>()?;
    let v = json!({ "operator": "IN", "operand": lhs, "query": sub, "type": "BOOLEAN" });
    Ok(if negated { not_bool(v) } else { v })
}

/// The subquery of `lhs IN (sub)`, each of its columns converted to its left operand's type where
/// that is the type the two are compared at, as Postgres converts it: `r IN (SELECT id ..)` over a
/// `numeric` `r` and an `integer` `id` compares `r = id::numeric`. `base` is the width of the context
/// the subquery reads, where its own row starts in the level numbering ([`Scope::base`]).
///
/// [`coerce_in_operand`] converts the left operand when the subquery's column has the type they meet
/// at, and refuses the other way round, because the conversion is not its to make. Only the
/// conversions a comparison `x = c` makes in that place ([`make_cmp`]) are made here, so `x IN
/// (SELECT c ..)` and `EXISTS (.. WHERE x = c)` keep one encoding: an `integer` column against a
/// `numeric` operand, a temporal column against an operand of the temporal type they meet at, and a
/// column against an opaque operand ([`cast_into`], named as `x = c` names it). Any other pair keeps
/// the refusal: a `text` operand against an `integer` column, say, which Postgres rejects. A row
/// value's arity is checked before this runs.
fn widen_in_subquery(lhs: &[Value], sub: Value, sub_cols: OutCols, base: usize) -> (Value, OutCols) {
    let widened: Vec<Option<String>> = lhs
        .iter()
        .zip(&sub_cols)
        .map(|(x, (_, t))| {
            let xt = ty_of(x);
            let ct = common_type(&xt, t);
            let to_operand = ct == xt && ct != *t;
            let allowed = (xt == "REAL" && t == "INTEGER")
                || (is_temporal(&xt) && is_temporal(t))
                || (is_opaque(&xt) && !is_opaque(t));
            (to_operand && allowed && !is_null_lit(x)).then_some(ct)
        })
        .collect();
    if widened.iter().all(Option::is_none) {
        return (sub, sub_cols);
    }
    let target: Vec<Value> = sub_cols
        .iter()
        .zip(&widened)
        .zip(lhs)
        .enumerate()
        .map(|(j, (((_, t), w), x))| {
            let col = json!({ "column": base + j, "type": t });
            match w {
                Some(ct) => cast_into(col, ct, x),
                None => col,
            }
        })
        .collect();
    let cols = sub_cols.into_iter().zip(widened).map(|((n, t), w)| (n, w.unwrap_or(t))).collect();
    (json!({ "project": { "target": target, "source": sub } }), cols)
}

/// `x = ANY(rhs)` and `x <> ALL(rhs)`, in each of the operand shapes Postgres allows on the right.
///
/// ## Why only those two comparison operators
///
/// Postgres allows any comparison under either quantifier, and the prover looks like it agrees: it
/// reads an operator of the form `"<cmp> <quant>"` off a relation-valued node and evaluates it with
/// `quant_cmp`, which implements the three-valued truth table exactly (`normal.rs:517`). But for the
/// *ordered* comparisons that function reaches `fn cmp`, which opens with
/// `assert!(matches!(ty, Integer | Real | String))` and takes no type guard on the way in — unlike
/// the plain binary-comparison path, which checks the operand type before dispatching. So
/// `d > ANY (SELECT ..)` over a DATE or VARBINARY column does not cost a proof, it *panics the
/// prover*. `= ANY` and `<> ALL` take the equality branch instead, which goes through `self.equal`
/// and is total.
///
/// The remaining two pairings, `= ALL` and `<> ANY`, take that same total equality branch and so
/// are not a panic hazard — but neither is `IN`, so they would need the relation-valued form, which
/// nothing in this frontend emits yet. They are refused for want of a case to justify testing it.
///
/// Refusing them costs nothing measurable: in practice a quantified comparison is essentially always
/// `= ANY` or `<> ALL`, and both of those are handled.
///
/// ## An aggregate underneath one is still refused
///
/// [`contains_agg`] does not walk into these nodes, so `count(*) = ANY(..)` on its own does not mark
/// the query as aggregated. That is a coverage gap, not the [`OPAQUE_AGGS`] hazard again — both ways
/// out of it are refusals, never a demotion. On the scalar path the aggregate reaches [`lower_expr`]'s
/// function arm and is refused as "in scalar position" (pinned by a test); where the query is
/// aggregated for some other reason, the expression reaches `lower_post`, which has no arm for these
/// and refuses too (one corpus case does exactly that).
fn lower_quantified(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    left: &Expr,
    op: &BinaryOperator,
    right: &Expr,
    all: bool,
) -> Result<Value> {
    let quant = if all { "ALL" } else { "ANY" };
    if !matches!((all, op), (false, BinaryOperator::Eq) | (true, BinaryOperator::NotEq)) {
        return Err(unsupported(format!(
            "{op} {quant} (only `= ANY` and `<> ALL` are lowered)"
        )));
    }
    // Parentheses around the operand are syntax: `ANY((SELECT ..))` is `ANY(SELECT ..)`.
    let mut rhs = right;
    while let Expr::Nested(inner) = rhs {
        rhs = inner;
    }
    match rhs {
        // `x = ANY (SELECT ..)` *is* `x IN (SELECT ..)`, and `x <> ALL (SELECT ..)` is its negation
        // — the same three-valued truth table, not just agreement on non-NULL input. The prover
        // reaches identical logic either way (`IN` is literally `quant_cmp("SOME", "=", ..)`), and
        // going through the same function here makes the two spellings produce identical IR, which
        // is what lets a rewrite between them be proved.
        Expr::Subquery(q) => lower_in_subquery(cat, scope, fns, left, q, all),

        // `x = ANY (ARRAY[a, b, c])` -> `(x = a) OR (x = b) OR (x = c)`, and ALL -> AND over `<>`.
        // Exact, NULLs included: three-valued OR is TRUE when some disjunct is, NULL when none is
        // and one is NULL, and FALSE otherwise — ANY's truth table verbatim, and dually for ALL.
        // The empty array lands on the connective's identity, and SQL agrees with that too: `= ANY`
        // of nothing is FALSE, `<> ALL` of nothing is TRUE.
        //
        // This is the one shape the Python preprocessor already rewrites (`desugar_any_all`), so it
        // never survives to reach us today. It is here so that stage does not have to be ported.
        Expr::Array(arr) => {
            let l = lower_expr(cat, scope, fns, left)?;
            let cmp = if all { "<>" } else { "=" };
            let elems: Vec<Value> =
                arr.elem.iter().map(|e| lower_expr(cat, scope, fns, e)).collect::<Result<_>>()?;
            // The expansion compares `x` with each *element*, which is only what `ANY` does when
            // every element is a scalar: over `ARRAY[t.tags]`, with `tags` an array, `ANY` ranges
            // over the leaves of the two-dimensional result, not over `tags` itself. Arrays lower
            // to the opaque VARBINARY, as do other values that are not arrays, so a column or an
            // expression of opaque type is refused rather than guessed at. A parameter or a literal
            // is a scalar whatever its inferred type: under the binding contract each `$N` is one
            // value, typed by what it is compared with.
            // By this point `casts::rewrite` has spelled each `$N` as a call `qpN(0)`.
            let leaf = |e: &Expr| {
                let mut e = e;
                while let Expr::Nested(inner) = e {
                    e = inner;
                }
                match e {
                    Expr::Value(_) => true,
                    Expr::Function(f) => {
                        let n = obj_name(&f.name).to_lowercase();
                        n.strip_prefix("qp").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
                    }
                    _ => false,
                }
            };
            if arr.elem.iter().zip(&elems).any(|(e, v)| !leaf(e) && is_opaque(&ty_of(v))) {
                return Err(unsupported(format!(
                    "{op} {quant} over an ARRAY[..] with an element of opaque type"
                )));
            }
            let terms: Vec<Value> = elems.into_iter().map(|v| make_cmp(cmp, l.clone(), v)).collect();
            Ok(match terms.len() {
                0 => {
                    let lit = if all { "TRUE" } else { "FALSE" };
                    json!({ "operator": lit, "operand": [], "type": "BOOLEAN" })
                }
                1 => terms.into_iter().next().unwrap(),
                _ => {
                    let join = if all { "AND" } else { "OR" };
                    json!({ "operator": join, "operand": terms, "type": "BOOLEAN" })
                }
            })
        }

        // Everything else — an array-valued parameter, an array-typed column, `ARRAY(..)` — has no
        // element list to expand and no relation to quantify over. It becomes an uninterpreted
        // boolean symbol applied to the two operands, the same treatment `LIKE` gets.
        //
        // Sound because it is a *function*: `x = ANY(A)` is determined by `x` and `A` alone, so the
        // real semantics is one of the interpretations the prover quantifies over, and whatever it
        // proves for all of them holds for that one. Two things have to be part of the symbol's
        // identity for that to survive, and both are in the name: the comparison operator and the
        // quantifier, so `= ANY` can never unify with `<> ALL`.
        //
        // The prover leaves the symbol genuinely free. `shared.rs:app` declares it over the *option*
        // sorts and asserts no axiom about it — in particular not the strict NULL propagation
        // `null.rs` builds into the operators it does model. That distinction is load-bearing here,
        // because `= ANY` is not strict: `NULL = ANY(ARRAY[])` is FALSE, not NULL. A strictness
        // axiom would have been an unsound assumption about this symbol; there isn't one.
        _ => {
            let l = lower_expr(cat, scope, fns, left)?;
            let r = lower_expr(cat, scope, fns, rhs)?;
            Ok(json!({
                "operator": format!("{op} {quant}"), "operand": [l, r], "type": "BOOLEAN"
            }))
        }
    }
}

/// The fields of the two rows a comparison is of: both operands a row the query writes out, of
/// as many fields.
fn two_rows<'a>(left: &'a Expr, right: &'a Expr) -> Result<(&'a [Expr], &'a [Expr])> {
    let (Expr::Tuple(l), Expr::Tuple(r)) = (left, right) else {
        return Err(unsupported("row comparison against a non-row operand"));
    };
    if l.len() != r.len() {
        return Err(schema(format!(
            "row comparison arity: {} column(s) on the left, {} on the right",
            l.len(),
            r.len()
        )));
    }
    // Postgres writes the row of no fields `ROW()`, which is no tuple here; a comparison of none
    // has no field to read.
    if l.is_empty() {
        return Err(unsupported("row comparison of two rows of no fields"));
    }
    Ok((l, r))
}

/// `(l1, .., ln) op (r1, .., rn)` for an ordering `op`: `<`, `<=`, `>` or `>=`.
///
/// Postgres reads the two rows from the left and stops at the first pair of fields that is not two
/// equal values: where one of the two is NULL the comparison is NULL, and otherwise it is that
/// pair's. Two rows equal in every field are `<=` and `>=` one another and not `<` or `>`. That is
/// what the comparison of the first fields says, or, where they are equal, of the second, and so
/// on, the last pair alone being compared by `op` itself:
///
/// ```text
/// (a, b, c) <= (x, y, z)   is   a < x OR (a = x AND b < y) OR (a = x AND b = y AND c <= z)
/// ```
///
/// in three-valued logic too. Up to the first pair that is not two equal values every term is
/// FALSE; that pair's term is the pair's comparison, NULL where one of the two is; and each term
/// after it holds that pair's `=`, so it is FALSE or NULL and changes nothing. Each field's
/// comparison is a scalar's ([`lower_comparison`]), with its coercion and its collation.
fn row_order(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    op: &BinaryOperator,
    le: &[Expr],
    re: &[Expr],
) -> Result<Value> {
    let strict = match op {
        BinaryOperator::Lt | BinaryOperator::LtEq => BinaryOperator::Lt,
        _ => BinaryOperator::Gt,
    };
    let mut terms: Vec<Value> = Vec::new();
    for k in 0..le.len() {
        let mut all: Vec<Value> = Vec::new();
        for j in 0..k {
            all.push(lower_comparison(cat, scope, fns, &BinaryOperator::Eq, &le[j], &re[j])?);
        }
        let last = if k + 1 == le.len() { op } else { &strict };
        all.push(lower_comparison(cat, scope, fns, last, &le[k], &re[k])?);
        terms.push(if all.len() == 1 { all.remove(0) } else { connective(&BinaryOperator::And, all) });
    }
    Ok(if terms.len() == 1 { terms.remove(0) } else { connective(&BinaryOperator::Or, terms) })
}

/// Positive row match: `AND(l_i = r_i)` for a row-constructor comparison.
fn row_match(ls: &[Value], relems: &[Expr], cat: &Catalog, scope: &Scope, fns: &Fns) -> Result<Value> {
    let mut eqs: Vec<Value> = Vec::new();
    for (l, re) in ls.iter().zip(relems) {
        eqs.push(make_cmp("=", l.clone(), lower_expr(cat, scope, fns, re)?));
    }
    Ok(if eqs.len() == 1 {
        eqs.into_iter().next().unwrap()
    } else {
        json!({ "operator": "AND", "operand": eqs, "type": "BOOLEAN" })
    })
}

/// Refuse the array constructors [`array_call`] does not take: the empty one, whose element type
/// only a cast around it can say, and the bare `[..]`, which is not Postgres.
fn array_shape(arr: &sqlparser::ast::Array) -> Result<()> {
    if !arr.named {
        return Err(unsupported("array constructor without ARRAY"));
    }
    if arr.elem.is_empty() {
        return Err(unsupported("empty ARRAY[]"));
    }
    Ok(())
}

/// `ARRAY[e1, .., en]` as an opaque constructor over its elements, each converted to their common
/// type, and named after that type.
///
/// Opaque, and so not strict: `ARRAY[NULL]` is a one-element array, not NULL. The element type is in
/// the name because the IR carries every array as one opaque type, and `ARRAY[1]` and `ARRAY['1']`
/// are different values. Only reached outside `= ANY(..)`, where the constructor is expanded
/// instead (`lower_quantified`).
///
/// An array of values whose `=` is not identity compares its elements with that `=`, so it is named
/// after them ([`COARSE_OPAQUE`]): VARBINARY to the provers, and to [`crate::equality`] an array of
/// `numeric`. An array of values whose `=` is identity is [`IDENTITY_OPAQUE`].
fn array_call(elems: Vec<Value>) -> Value {
    let ty = elems.iter().map(ty_of).reduce(|a, b| common_type(&a, &b)).unwrap_or_else(|| "VARBINARY".into());
    // An element coerced into an opaque type is converted as the element that gave it that type
    // would be compared (`types::cast_into`).
    let like = elems.iter().find(|v| is_opaque(&ty_of(v))).or(elems.first()).cloned();
    let operand: Vec<Value> = elems
        .into_iter()
        .map(|v| match &like {
            Some(l) => cast_into(v, &ty, l),
            None => cast_to(v, &ty),
        })
        .collect();
    let array = coarse_class(&ty).map_or_else(|| IDENTITY_OPAQUE.to_string(), |c| format!("{COARSE_OPAQUE}{c}[]"));
    json!({ "operator": format!("q_array_{}", name_part(&ty).to_lowercase()), "operand": operand, "type": array })
}

/// The indices of a subscript chain `a[i]..[j]`, refusing a slice and a field selection.
fn subscript_indices(chain: &[AccessExpr]) -> Result<Vec<&Expr>> {
    chain
        .iter()
        .map(|a| match a {
            AccessExpr::Subscript(Subscript::Index { index }) => Ok(index),
            AccessExpr::Subscript(Subscript::Slice { .. }) => Err(unsupported("array slice")),
            AccessExpr::Dot(_) => Err(unsupported("field selected from a composite value")),
        })
        .collect()
}

/// `a[i]..[j]` as one opaque call over the base and every index, named after their types.
///
/// One call, not one per index, because the chain is not a composition: over a two-dimensional `m`,
/// `m[1][2]` is an element, while `(m[1])[2]` is NULL, since a subscript with too few indices is.
/// Typed VARBINARY, because the element type is not something the IR carries (an array is opaque
/// whatever it holds).
///
/// An element of an array whose elements' `=` is not identity, or a part of a `jsonb`, is such a
/// value too, and named after it ([`COARSE_OPAQUE`]). Any other is a value of a type the frontend does
/// not know, plain VARBINARY, though the array's `=` is identity: what a subscript yields is not
/// always an element of the same kind, and `point`'s `p[0]` is a float.
fn subscript_call(operand: Vec<Value>) -> Value {
    let types: Vec<String> = operand.iter().map(|v| name_part(&ty_of(v)).to_lowercase()).collect();
    let element = operand
        .first()
        .and_then(|base| coarse_class(&ty_of(base)).map(|c| opaque_of_class(c.trim_end_matches("[]"))))
        .unwrap_or_else(|| "VARBINARY".to_string());
    json!({ "operator": format!("q_subscript_{}", types.join("_")), "operand": operand, "type": element })
}

/// Lower one of the pattern-matching predicates to its named uninterpreted operator.
#[allow(clippy::too_many_arguments)]
fn lower_match(
    cat: &Catalog,
    scope: &Scope,
    fns: &Fns,
    op: &str,
    negated: bool,
    expr: &Expr,
    pattern: &Expr,
    has_escape: bool,
) -> Result<Value> {
    if has_escape {
        return Err(unsupported(format!("{op} ... ESCAPE")));
    }
    let l = lower_expr(cat, scope, fns, expr)?;
    let p = lower_expr(cat, scope, fns, pattern)?;
    let v = json!({ "operator": op, "operand": [l, p], "type": "BOOLEAN" });
    Ok(if negated { not_bool(v) } else { v })
}

/// A column reference, by its folded qualifier and name (see [`fold_name`]).
fn col_ref(scope: &Scope, qual: Option<&str>, name: &str) -> Result<Value> {
    // Under an outer `JOIN ... USING`, an unqualified merged name is the preserved side's value
    // (`COALESCE` of both, for FULL) -- not whichever binding resolution happens to reach first.
    if scope.merged_conflict(qual, name) {
        return Err(unsupported(format!("unqualified {name} merged by an outer JOIN ... USING")));
    }
    // Under any join, a merged name over two types is the two sides' common type (#385).
    if scope.retyped_conflict(qual, name) {
        return Err(unsupported(format!("unqualified {name} merged by JOIN ... USING over two types")));
    }
    match scope.try_resolve(qual, name)? {
        Some((idx, ty)) => Ok(json!({ "column": idx, "type": ty })),
        // A bare name that is a binding's own is Postgres's whole-row reference.
        None if qual.is_none() && scope.binds.iter().any(|b| b.alias == name) => {
            Err(unsupported(format!("whole-row reference {name}")))
        }
        None => Err(schema(format!(
            "unresolved column {}{} (correlated subquery or unknown column)",
            qual.map(|q| format!("{q}.")).unwrap_or_default(),
            name
        ))),
    }
}

/// A literal. Numbers and strings are emitted as `types` encodes constants: see
/// [`number_literal`] and [`string_literal`].
fn lower_value(v: &SqlValue) -> Result<Value> {
    use SqlValue::*;
    Ok(match v {
        Number(n, _) => number_literal(n).map_err(unsupported)?,
        SingleQuotedString(s) | DoubleQuotedString(s) | NationalStringLiteral(s) => string_literal(s),
        Boolean(b) => {
            json!({ "operator": if *b { "TRUE" } else { "FALSE" }, "operand": [], "type": "BOOLEAN" })
        }
        Null => json!({ "operator": "NULL", "operand": [], "type": "INTEGER" }),
        other => return Err(unsupported(format!("literal {other:?}"))),
    })
}

/// Operator string and result type for a binary operator (operand coercion is applied by the caller
/// for comparisons via [`make_cmp`]).
fn binop(op: &BinaryOperator, l: &Value, r: &Value) -> Result<(String, String)> {
    use BinaryOperator::*;
    let s = match op {
        Eq => "=",
        NotEq => "<>",
        Lt => "<",
        Gt => ">",
        LtEq => "<=",
        GtEq => ">=",
        Plus => "+",
        Minus => "-",
        Multiply => "*",
        Divide => "/",
        Modulo => "%",
        // MySQL's integer division, which only its grammar has ([`crate::mysql::arith`]).
        MyIntegerDivide => "DIV",
        And => "AND",
        Or => "OR",
        StringConcat => "||",
        other => return Err(unsupported(format!("binary op {other:?}"))),
    };
    let ty = match op {
        Eq | NotEq | Lt | Gt | LtEq | GtEq | And | Or => "BOOLEAN".to_string(),
        StringConcat => "VARCHAR".to_string(),
        MyIntegerDivide => "INTEGER".to_string(),
        _ if ty_of(l) == "REAL" || ty_of(r) == "REAL" => "REAL".to_string(),
        _ => "INTEGER".to_string(),
    };
    Ok((s.to_string(), ty))
}
