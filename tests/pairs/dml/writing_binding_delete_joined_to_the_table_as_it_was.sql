-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect lean: unsupported
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). Every part of the statement reads
--   the tables as they were before it
-- argument: the query still reads the deleted rows in t, each with the a its DELETE returns
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT w.id, t.a FROM w JOIN t ON t.id = w.id;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id, a) SELECT w.id, w.a FROM w;
