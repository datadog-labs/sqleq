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
-- origin: LATERAL before a call whose arguments name no column says nothing (src/unnest.rs)
-- argument: the call names no column of t, so it returns the same rows beside every row of t, and
--   the WHERE is the join's ON
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.id FROM t, LATERAL unnest($1::integer[]) AS u (x) WHERE u.x = t.a;
SELECT t.id FROM t JOIN unnest($1::integer[]) AS u (x) ON u.x = t.a;
