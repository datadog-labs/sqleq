-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest over closed arrays that is an item of a select list is the same call in
--   that SELECT's FROM (src/unnest.rs); `= ANY` over the array is membership in those rows only
--   where only whether it is TRUE is read, which under a NOT it is not
-- witness: t = {(1, 1, 'x')}, $1 = NULL: A returns 1, the call having no rows, and B nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE NOT (a IN (SELECT s.k FROM (SELECT unnest($1::integer[]) AS k) AS s));
SELECT id FROM t WHERE NOT (a = ANY($1::integer[]));
