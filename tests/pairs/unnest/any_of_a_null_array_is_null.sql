-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: outside a filter `= ANY` over an array and IN over its rows are two values: a NULL array
--   has no rows (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = NULL: A returns NULL, B returns false
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.a = ANY($1::integer[]) FROM t;
SELECT t.a IN (SELECT * FROM unnest($1::integer[])) FROM t;
