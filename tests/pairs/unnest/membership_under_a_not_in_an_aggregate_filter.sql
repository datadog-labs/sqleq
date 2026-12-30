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
-- origin: an aggregate's FILTER under a NOT: `= ANY` there stays the array's (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = NULL: A returns 0 and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT count(*) FILTER (WHERE NOT (a = ANY($1::integer[]))) FROM t;
SELECT count(*) FILTER (WHERE a NOT IN (SELECT * FROM unnest($1::integer[]))) FROM t;
