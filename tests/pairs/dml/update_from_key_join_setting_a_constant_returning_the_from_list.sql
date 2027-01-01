-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: a RETURNING list that reads its statement's FROM list is read over the matches of the
--   join, under the assumption that no row of the target matches twice (docs/SOUNDNESS.md,
--   "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"). A SET that reads
--   nothing of the list, under a list that does
-- argument: u.k is a key; the two conditions are one conjunction in two orders
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = 0 FROM u WHERE u.k = t.c AND u.n = 1 RETURNING t.id, u.s, u.x + 1;
UPDATE t SET a = 0 FROM u WHERE u.n = 1 AND t.c = u.k RETURNING t.id, u.s, 1 + u.x;
