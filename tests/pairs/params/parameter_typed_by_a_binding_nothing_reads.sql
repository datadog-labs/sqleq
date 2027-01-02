-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #582: Postgres types an untyped $1 at its first use, read or not: the binding
--   c, which nothing reads and the frontend drops, makes $1 a numeric, and the plan typed it
--   from what was left, as an integer, to which a < $1 is a <= $1 - 1
-- witness: t = {(1, 2, 0)}, $1 = 2.5: A returns 2 and B returns no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
WITH c AS (SELECT id FROM t WHERE n < $1) SELECT a FROM t WHERE a < $1;
WITH c AS (SELECT id FROM t WHERE n < $1) SELECT a FROM t WHERE a <= $1 - 1;
