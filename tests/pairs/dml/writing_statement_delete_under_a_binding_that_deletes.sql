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
-- argument: the binding returns the keys of the rows it deletes, which are not NULL, so IN and
--   EXISTS pick the same rows of u
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) DELETE FROM u WHERE k IN (SELECT id FROM w);
WITH w AS (DELETE FROM t WHERE 1 = b RETURNING id) DELETE FROM u WHERE EXISTS (SELECT 1 FROM w WHERE w.id = u.k);
