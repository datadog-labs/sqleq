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
--   whose `SET` reads the `FROM` list"). A filter on the target beside the join, as NOT x IN and
--   as x NOT IN over the distinct values
-- argument: u.k is a key, so a row of t matches at most one row of u and both statements are
--   determinate; the subquery returns no NULL, so NOT (id IN S) is id NOT IN S, and DISTINCT does
--   not change membership
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
CREATE TABLE w (k bigint, x integer);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c AND NOT t.id IN (SELECT k FROM w WHERE k IS NOT NULL);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c AND t.id NOT IN (SELECT DISTINCT k FROM w WHERE k IS NOT NULL);
