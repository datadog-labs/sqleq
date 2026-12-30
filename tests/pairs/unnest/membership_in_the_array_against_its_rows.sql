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
--   rows of unnest of that array where the pair reads those rows (src/unnest.rs)
-- argument: in a filter `a = ANY(A)` and `a IN (the rows of A)` keep the same rows: they differ
--   only over a NULL array, NULL against false
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a = ANY($1::integer[]);
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[]));
