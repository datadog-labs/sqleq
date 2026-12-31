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
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes")
-- argument: the query reads id and a of the binding, which both lists return
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING *) SELECT w.id, w.a, u.x FROM w JOIN u ON u.k = w.id;
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING id, a) SELECT w.id, w.a, u.x FROM w JOIN u ON w.id = u.k;
