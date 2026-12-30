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
-- origin: the result of a WHEN is a value the CASE returns, and `= ANY` there stays the array's
--   (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = NULL: A's CASE is NULL and A returns 1, B's is false and B
--   returns no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE (CASE WHEN id > 0 THEN a = ANY($1::integer[]) END) IS NULL;
SELECT id FROM t WHERE (CASE WHEN id > 0 THEN a IN (SELECT * FROM unnest($1::integer[])) END) IS NULL;
