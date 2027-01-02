-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: a list that is read and holds a subquery is refused, not lowered (docs/SOUNDNESS.md,
--   "A `WITH` binding that writes"). The subquery reads the tables as they were
-- witness: t = {(1, 5, 1)}: A returns 1, the row being still in t for the subquery, and B
--   returns 0
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING (SELECT count(*) FROM t) AS n) SELECT n FROM w;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING (SELECT count(*) FROM t WHERE b IS DISTINCT FROM 1) AS n) SELECT n FROM w;
