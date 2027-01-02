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
--   whose `SET` reads the `FROM` list"). Two FROM items, each joined to the target on its key
-- argument: u.k and v.k are keys, so a row of t matches at most one pair of rows; the sum and the
--   list are in either order
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
CREATE TABLE v (k bigint PRIMARY KEY, x integer);
UPDATE t SET a = u.x + v.x FROM u, v WHERE u.k = t.c AND v.k = t.id;
UPDATE t SET a = v.x + u.x FROM v, u WHERE v.k = t.id AND u.k = t.c;
