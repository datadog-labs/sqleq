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
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The rows goal is the pair the two
--   DELETEs are
-- argument: u.k is a key, so a row of t matches at most one row of u and is deleted, and
--   returned, once
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t USING u WHERE u.k = t.id AND u.x = 1 RETURNING t.id) SELECT id FROM w;
WITH w AS (DELETE FROM t WHERE id IN (SELECT k FROM u WHERE x = 1) RETURNING id) SELECT id FROM w;
