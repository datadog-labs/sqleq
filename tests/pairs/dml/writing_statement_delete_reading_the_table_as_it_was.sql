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
-- origin: a statement that writes several tables is a goal for each table, each of its
--   statements read over the tables as they were (docs/SOUNDNESS.md, "Several statements that
--   write")
-- argument: the statement reads t as it was, where the rows the binding deletes still are: they
--   are the rows the binding returns
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) DELETE FROM u WHERE k IN (SELECT id FROM w);
WITH w AS (DELETE FROM t WHERE b = 1) DELETE FROM u WHERE k IN (SELECT id FROM t WHERE b = 1);
