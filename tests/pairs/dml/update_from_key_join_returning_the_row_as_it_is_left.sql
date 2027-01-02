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
--   "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"). The target's columns in
--   the list are the row's as the statement leaves it, not as it was: the row matched held
--   u.x in a, and the row returned holds 0
-- witness: t = {(1, 7, 100)}, u = {(100, 7)}: A returns (0, 100), B returns (7, 100)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
UPDATE t SET a = 0 FROM u WHERE u.k = t.c AND t.a = u.x RETURNING a, u.k;
UPDATE t SET a = 0 FROM u WHERE u.k = t.c AND t.a = u.x RETURNING u.x, u.k;
