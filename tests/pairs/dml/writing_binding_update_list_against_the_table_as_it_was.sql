-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). What the binding wrote shows in
--   its list only
-- witness: t = {(1, 5, 1)}: A returns 6, what the UPDATE stores, and B returns 5, what the query
--   around the binding still reads in t
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id, a) SELECT w.a FROM w;
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id, a) SELECT t.a FROM w JOIN t ON t.id = w.id;
