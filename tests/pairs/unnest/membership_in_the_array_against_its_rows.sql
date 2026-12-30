-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the table of a call is not tied to `= ANY` over the same array, which stays a symbol of
--   the parameter (src/unnest.rs): a pair the plan cannot decide
-- argument: in a filter `a = ANY(A)` and `a IN (the rows of A)` keep the same rows: they differ
--   only over a NULL array, NULL against false
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a = ANY($1::integer[]);
SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[]));
