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
-- origin: the rows a binding returns are the rows as it leaves them, and the table the
--   statement reads beside it holds them as they were (docs/SOUNDNESS.md, "Several statements
--   that write")
-- witness: t = {(1, 5, 1)}, u = {(1, 0), (2, 5)}: A reads the 0 the binding stored and deletes
--   (1, 0); B reads the 5 the table held and deletes (2, 5)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING id, a) DELETE FROM u WHERE x IN (SELECT a FROM w);
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING id, a) DELETE FROM u WHERE x IN (SELECT a FROM t WHERE b = 1);
