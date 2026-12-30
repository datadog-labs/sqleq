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
-- origin: the gather rule read by the provers: DISTINCT on the unnest side stores one of two equal rows
-- witness: rows (1, 'x'), (1, 'x'): the VALUES side stores two rows, the unnest side one
CREATE TABLE t (a integer, b text);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT DISTINCT u.a, u.b FROM unnest($1::integer[], $2::text[]) AS u (a, b);
