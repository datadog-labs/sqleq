-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: the gather rule read by the provers: the rule binds one call of unnest, and two calls
--   joined are every pairing of their rows
-- witness: rows (1, 'x'), (2, 'y'): the VALUES side stores those two, the unnest side the four
--   rows (1, 'x'), (1, 'y'), (2, 'x'), (2, 'y')
CREATE TABLE t (a integer, b text);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT x.a, y.b FROM unnest($1::integer[]) AS x (a), unnest($2::text[]) AS y (b);
