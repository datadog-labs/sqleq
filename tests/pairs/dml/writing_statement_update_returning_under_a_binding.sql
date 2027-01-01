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
-- origin: a statement that writes under a binding that writes, and returns rows, is three
--   goals: the two tables and the rows (docs/SOUNDNESS.md, "Several statements that write")
-- argument: the two statements differ in how they spell the names of one column and one binding
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) UPDATE u SET x = 0 WHERE k IN (SELECT id FROM w) RETURNING k;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) UPDATE u SET x = 0 WHERE k IN (SELECT w.id FROM w) RETURNING u.k;
