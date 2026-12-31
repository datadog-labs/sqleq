-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: ONLY of a partitioned table, which holds no row of its own: the frontend does not model a
--   table that reads nothing, and refuses (ONLY t is read where every reference to the table in the
--   pair says it: the pair is then over one relation, the rows of t itself (docs/SOUNDNESS.md,
--   "`ONLY` is read where the pair names the table no other way"))
-- argument: every row of p is one of its partition p1, so ONLY p reads no row, and neither query
--   returns one
CREATE TABLE p (id bigint, a integer) PARTITION BY RANGE (id);
CREATE TABLE p1 PARTITION OF p FOR VALUES FROM (0) TO (100);
SELECT a FROM ONLY p;
SELECT a FROM ONLY p WHERE a > 0;
