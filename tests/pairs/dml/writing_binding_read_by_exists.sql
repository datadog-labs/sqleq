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
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The binding runs to the end,
--   whatever the query reads of it
-- witness: t = {(1, 0, 1), (2, 0, 1)}: both return true; A leaves no row, though EXISTS needs
--   one, and B leaves (2, 0, 1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT EXISTS (SELECT 1 FROM w);
WITH w AS (DELETE FROM t WHERE b = 1 AND id = (SELECT min(id) FROM t WHERE b = 1) RETURNING id) SELECT EXISTS (SELECT 1 FROM w);
