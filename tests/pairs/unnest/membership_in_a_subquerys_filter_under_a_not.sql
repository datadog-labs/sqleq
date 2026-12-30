-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: `= ANY` over a parameter's array, where only whether it is TRUE is read, is IN over the
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); the filter of a
--   subquery is such a position wherever the subquery stands, here under a NOT
-- argument: the two subqueries return the same rows, so one is empty exactly when the other is
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE NOT EXISTS (SELECT 1 FROM t AS s WHERE s.id = t.id AND s.a = ANY($1::integer[]));
SELECT id FROM t WHERE NOT EXISTS (SELECT 1 FROM t AS s WHERE s.id = t.id AND s.a IN (SELECT * FROM unnest($1::integer[])));
