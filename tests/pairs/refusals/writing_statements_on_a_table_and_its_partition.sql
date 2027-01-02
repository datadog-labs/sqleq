-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: one statement that writes a partitioned table and its partition writes one row
--   twice, and is refused, not lowered (docs/SOUNDNESS.md, "Several statements that write").
--   The refusal here is the catalog's, which reads no columns for a partition; the rule on a
--   table that does not keep its rows in a heap of its own is pinned in
--   writing_statements_on_a_partitioned_table_and_another.sql
-- witness: u = {(1, 9)}: A leaves (5, 9), the UPDATE of the statement itself standing over the
--   DELETE of its binding; B leaves no row
CREATE TABLE u (k bigint, x integer) PARTITION BY LIST (x);
CREATE TABLE u9 PARTITION OF u FOR VALUES IN (9);
WITH w AS (DELETE FROM u9 WHERE k = 1) UPDATE u SET k = 5 WHERE k = 1;
WITH w AS (UPDATE u SET k = 5 WHERE k = 1) DELETE FROM u9 WHERE k = 1;
