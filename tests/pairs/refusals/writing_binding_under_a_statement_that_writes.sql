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
-- origin: a statement that writes, under a binding that writes, is refused, not lowered
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). It reads the tables as they were,
--   the binding's target among them
-- witness: t = {(1, 5, 1)}, u = {(1, 9)}: A deletes the row of u, t holding id 1 still for the
--   statement, and B leaves it; both leave t empty
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) DELETE FROM u WHERE k IN (SELECT id FROM t);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) DELETE FROM u WHERE k IN (SELECT id FROM t WHERE b IS DISTINCT FROM 1);
