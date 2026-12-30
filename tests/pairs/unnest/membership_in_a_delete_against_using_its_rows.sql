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
-- origin: `= ANY` over a parameter's array, where only whether it is TRUE is read, is IN over the
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); a DELETE that
--   joins the call's rows against one that asks the array
-- argument: a row of t is deleted once however many elements equal its id, and is deleted by B
--   exactly when some element does
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
DELETE FROM t USING unnest($1::bigint[]) AS u (x) WHERE t.id = u.x;
DELETE FROM t WHERE id = ANY($1::bigint[]);
