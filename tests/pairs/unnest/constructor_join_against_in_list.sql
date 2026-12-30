-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: unnest of an ARRAY[..] of constants is the VALUES list of its elements (src/unnest.rs)
-- argument: the three elements are distinct, so the join returns a row of t once where its a is one
--   of them
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.id FROM t JOIN unnest(ARRAY[1, 2, 3]) AS u (x) ON u.x = t.a;
SELECT t.id FROM t WHERE t.a IN (1, 2, 3);
