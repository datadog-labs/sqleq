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
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs); the call in a CTE
-- argument: the CTE is the call's rows, and a row's id is IN them exactly when some element equals
--   it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
WITH k AS (SELECT x FROM unnest($1::bigint[]) AS u (x)) SELECT id FROM t WHERE id IN (SELECT x FROM k);
SELECT id FROM t WHERE id = ANY($1::bigint[]);
