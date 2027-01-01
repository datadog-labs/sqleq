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
-- origin: a RETURNING item that reads the whole row of a relation of the FROM list is refused,
--   not lowered (docs/SOUNDNESS.md, "An `UPDATE … FROM` whose `RETURNING` reads the `FROM`
--   list"; #535)
-- witness: t = {(1, 10, 100, 'p')}, u = {(100, 7, 1, 's'), (10, 8, 2, 'z')}: A returns the row
--   (100, 7, 1, s) and B the row (10, 8, 2, z)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET b = 'q' FROM u WHERE u.k = t.c RETURNING u;
UPDATE t SET b = 'q' FROM u WHERE u.k = t.a RETURNING u;
