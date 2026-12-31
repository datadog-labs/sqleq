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
-- catalog: inferred-seeded
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). Only one side reads its FROM list, so only that side is
--   read over its join: the other is a plain UPDATE under an EXISTS
-- argument: u.k is a key, so a row of t matches at most one row of u and both statements are
--   determinate; every row it writes takes u.x from a row whose x is 5, and those are the rows B's
--   EXISTS keeps
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c AND u.x = 5;
UPDATE t SET a = 5 WHERE EXISTS (SELECT 1 FROM u WHERE u.k = t.c AND u.x = 5);
