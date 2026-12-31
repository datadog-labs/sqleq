-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). Every part of the statement reads
--   the tables as they were before it
-- witness: t = {(1, 0, 1)}: A returns 1, the row being still in t for the query, and B returns
--   0; both leave no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT count(*) FROM t;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT count(*) FROM t WHERE b IS DISTINCT FROM 1;
