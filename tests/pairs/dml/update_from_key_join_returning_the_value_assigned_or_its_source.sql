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
--   "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"). The row returned holds
--   the value stored: the assigned column is its source, cast to the column's type
-- argument: u.k is a key; t.a after the statement is u.x, an integer stored in an integer column
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c RETURNING t.id, t.a;
UPDATE t SET a = u.x FROM u WHERE u.k = t.c RETURNING t.id, u.x;
