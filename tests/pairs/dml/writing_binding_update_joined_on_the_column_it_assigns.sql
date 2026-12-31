-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The list of an UPDATE returns
--   what the statement stores
-- witness: t = {(1, 0, 2)}, u = {(1, 9), (2, 8)}, $1 = 1, $2 = 2: A returns (1, 9), joining on
--   the a it stored, and B returns (1, 8)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = $1 WHERE b = $2 RETURNING *) SELECT w.id, u.x FROM w JOIN u ON u.k = w.a;
WITH w AS (UPDATE t SET a = $1 WHERE b = $2 RETURNING *) SELECT w.id, u.x FROM w JOIN u ON u.k = $2;
