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
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The binding's statement can name
--   the bindings before it
-- argument: s is the subquery it names
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH s AS (SELECT k FROM u WHERE x = 1), w AS (DELETE FROM t WHERE id IN (SELECT k FROM s) RETURNING id) SELECT id FROM w;
WITH w AS (DELETE FROM t WHERE id IN (SELECT k FROM u WHERE x = 1) RETURNING id) SELECT id FROM w;
