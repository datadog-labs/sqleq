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
-- argument: two bindings that write two tables run whatever order they are written in and
--   whatever names them; the goals are matched by the table
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH x AS (DELETE FROM t WHERE b = 1 RETURNING id), y AS (DELETE FROM u WHERE x = 9 RETURNING k) SELECT id FROM x;
WITH y AS (DELETE FROM u WHERE x = 9), x AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT id FROM x;
