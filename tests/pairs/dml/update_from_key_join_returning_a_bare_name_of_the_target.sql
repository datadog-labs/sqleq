-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: a RETURNING list that reads its statement's FROM list is read over the matches of the
--   join, under the assumption that no row of the target matches twice (docs/SOUNDNESS.md,
--   "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"). A bare name the target
--   declares is the target's, as it is left
-- argument: u.k is a key; a is t.a, which the statement leaves as u.x + 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = u.x + 1 FROM u WHERE u.k = t.c RETURNING a, u.n;
UPDATE t SET a = u.x + 1 FROM u WHERE u.k = t.c RETURNING u.x + 1, u.n;
