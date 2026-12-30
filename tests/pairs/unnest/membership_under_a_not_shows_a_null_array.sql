-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: under a NOT `= ANY` over an array and IN over its rows are two predicates, and the first
--   stays the array's (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = NULL: A returns no row, the NOT of a NULL not being TRUE, and B
--   returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE NOT (a = ANY($1::integer[]));
SELECT id FROM t WHERE a NOT IN (SELECT * FROM unnest($1::integer[]));
