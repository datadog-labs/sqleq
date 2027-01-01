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
-- origin: where one statement writes more than one table, each must be one the DDL shows to
--   keep its rows in a heap of its own (docs/SOUNDNESS.md, "Several statements that write"):
--   a partitioned table holds its partitions' rows, and a write to one of them is a write to it
-- argument: the two statements delete the same rows of t and the same rows of u, and neither
--   reads the other's table
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint, x integer) PARTITION BY LIST (x);
CREATE TABLE u_rest PARTITION OF u DEFAULT;
WITH w AS (DELETE FROM t WHERE b = 1) DELETE FROM u WHERE x = 9;
WITH w AS (DELETE FROM u WHERE x = 9) DELETE FROM t WHERE b = 1;
