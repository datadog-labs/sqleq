-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: a RETURNING list that reads its statement's FROM list is read over the matches of the
--   join, under the assumption that no row of the target matches twice (docs/SOUNDNESS.md,
--   "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"). The value stored beside
--   its source: equal where the source is not NULL, and never distinct
-- witness: t = {(1, 10, 100)}, u = {(100, NULL)}: A returns (true, NULL), B returns (NULL, NULL)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c RETURNING t.a IS NOT DISTINCT FROM u.x, u.x;
UPDATE t SET a = u.x FROM u WHERE u.k = t.c RETURNING t.a = u.x, u.x;
