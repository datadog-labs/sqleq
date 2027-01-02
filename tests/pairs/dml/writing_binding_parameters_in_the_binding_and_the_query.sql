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
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes")
-- argument: b is not assigned, so every row the binding returns has b = $2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = $1 WHERE b = $2 RETURNING *) SELECT w.id, u.x FROM w JOIN u ON u.k = w.b;
WITH w AS (UPDATE t SET a = $1 WHERE b = $2 RETURNING *) SELECT w.id, u.x FROM w JOIN u ON u.k = $2;
