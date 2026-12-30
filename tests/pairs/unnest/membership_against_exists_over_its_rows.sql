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
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs)
-- argument: a = ANY(A) is TRUE exactly where some element of A equals a, which is where the EXISTS
--   finds a row; where it is not TRUE neither keeps the row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a = ANY($1::integer[]) OR b = 'x';
SELECT id FROM t WHERE EXISTS (SELECT 1 FROM unnest($1::integer[]) AS u (x) WHERE u.x = t.a) OR b = 'x';
