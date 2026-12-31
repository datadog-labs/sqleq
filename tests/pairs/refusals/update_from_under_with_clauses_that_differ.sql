-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). Each of the pair's two queries then holds a block about
--   the other statement, and a statement's WITH goes with the query in its place, so a pair of
--   this kind is refused unless its two WITH clauses are the same
-- argument: the two bindings of s differ in the spelling of one comparison and name the same rows;
--   s.k is u's key
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
WITH s AS (SELECT k, x FROM u WHERE x > 0) UPDATE t SET a = s.x FROM s WHERE s.k = t.c;
WITH s AS (SELECT k, x FROM u WHERE 0 < x) UPDATE t SET a = s.x FROM s WHERE s.k = t.c;
