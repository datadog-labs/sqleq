-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit-gather
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: the gather rule read by the provers: the unnest side stores a value computed from a column of the call
-- witness: rows (1, 'x'), (2, 'y'): the VALUES side stores a as 1 and 2, the unnest side as 2 and 3
CREATE TABLE t (a integer, b text);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT u.a + 1, u.b FROM unnest($1::integer[], $2::text[]) AS u (a, b);
