-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: unnest of several arrays is one relation, a row for each position (src/unnest.rs); the
--   shape of a batch lookup by two keys
-- argument: a row is IN the call's rows exactly when some row of the call equals it column by
--   column; a row of t with a NULL in a or b is kept by neither
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE (a, b) IN (SELECT * FROM unnest($1::integer[], $2::text[]));
SELECT id FROM t WHERE EXISTS (SELECT 1 FROM unnest($1::integer[], $2::text[]) AS u (x, y) WHERE u.x = t.a AND u.y = t.b);
