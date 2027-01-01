-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: a statement that writes several tables is a goal for each table, each of its
--   statements read over the tables as they were (docs/SOUNDNESS.md, "Several statements that
--   write")
-- argument: which of the two statements is the binding and which the statement itself changes
--   neither table: each reads the tables as they were
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1) DELETE FROM u WHERE x = 9;
WITH w AS (DELETE FROM u WHERE x = 9) DELETE FROM t WHERE b = 1;
