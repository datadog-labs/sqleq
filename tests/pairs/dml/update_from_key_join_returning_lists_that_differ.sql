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
-- catalog: inferred-seeded
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). Two RETURNING lists that differ, each read over the rows
--   its statement matched, as it leaves them
-- argument: u.k is a key, so a row of t matches at most one row of u and both statements are
--   determinate; c is not assigned, and c + 0 is c
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c AND u.n = $1 RETURNING t.id, t.c;
UPDATE t SET a = u.x FROM u WHERE t.c = u.k AND u.n = $1 RETURNING t.id, t.c + 0;
