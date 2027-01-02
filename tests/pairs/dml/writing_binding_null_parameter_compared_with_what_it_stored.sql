-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes")
-- witness: t = {(1, 5, 1)}, $1 = NULL, $2 = 1: A returns no row, a = NULL being true of none,
--   and B returns (1, NULL)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = $1 WHERE b = $2 RETURNING id, a) SELECT id, a FROM w WHERE a = $1::integer;
WITH w AS (UPDATE t SET a = $1 WHERE b = $2 RETURNING id, a) SELECT id, a FROM w;
