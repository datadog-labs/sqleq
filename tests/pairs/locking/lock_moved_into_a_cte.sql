-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #220: a lock on one table of a join, moved into a CTE over that table. The two return the same rows
--   with no other transaction running, and are proved with both lock clauses taken out
-- witness: r = {(1, 'one'), (2, 'two')}, t = {(1, 1, 'a')}, $1 = 1, under READ COMMITTED on Postgres 17, while another
--   transaction runs UPDATE t SET k = 2, s = 'b' WHERE id = 1 and commits: A returns no row and B returns (1, b, two)
CREATE TABLE r (k int PRIMARY KEY, v text);
CREATE TABLE t (id int PRIMARY KEY, k int, s text);
SELECT t.id, t.s, r.v FROM t JOIN r ON t.k = r.k WHERE t.id = $1 FOR UPDATE OF t;
WITH c AS (SELECT * FROM t WHERE id = $1 FOR UPDATE) SELECT c.id, c.s, r.v FROM c JOIN r ON c.k = r.k;
