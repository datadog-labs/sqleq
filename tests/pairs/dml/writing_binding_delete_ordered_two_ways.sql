-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: emit-reflexive-unordered
-- expect fuzz: counterexample-order
-- expect sqleq-solver: proved-literal-unordered
-- expect cvc5: proved-literal-unordered
-- expect lean: unsupported
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The final ORDER BY of the pair is
--   the queries'
-- witness: t = {(1, 0, 1), (2, 0, 1)}: A returns 1, 2 and B returns 2, 1
-- argument: both return the ids of the rows deleted, and delete the same rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT id FROM w ORDER BY id;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT id FROM w ORDER BY id DESC;
