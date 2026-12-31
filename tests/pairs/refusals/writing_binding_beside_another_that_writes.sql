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
-- origin: a second binding that writes is refused, not lowered (docs/SOUNDNESS.md, "A `WITH`
--   binding that writes"): one statement may then write one table twice, and nothing here
--   compares more than one table
-- witness: t = {(1, 5, 1)}, u = {(1, 9), (2, 8)}: both return 1 and leave t empty; A leaves u =
--   {(2, 8)} and B leaves u = {(1, 9)}
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id), y AS (DELETE FROM u WHERE x = 9 RETURNING k) SELECT id FROM w;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id), y AS (DELETE FROM u WHERE x = 8 RETURNING k) SELECT id FROM w;
