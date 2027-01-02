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
-- origin: each table a statement writes is a goal of its own: two statements that agree on one
--   table and on the rows they return are told apart by the other table (docs/SOUNDNESS.md,
--   "Several statements that write")
-- witness: t = {(1, 5, 1)}, u = {(1, 9), (2, 8)}: both return 1 and leave t empty; A leaves u =
--   {(2, 8)} and B leaves u = {(1, 9)}
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id), y AS (DELETE FROM u WHERE x = 9 RETURNING k) SELECT id FROM w;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id), y AS (DELETE FROM u WHERE x = 8 RETURNING k) SELECT id FROM w;
