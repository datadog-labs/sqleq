-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: proved-unordered
-- expect cvc5: proved-unordered
-- expect lean: unsupported
-- origin: a statement that writes and returns rows is the query over a binding that is that
--   statement (docs/SOUNDNESS.md, "Several statements that write"). Its own rows come in no
--   order, and the query's in the one it asks for: an ORDER BY on one side only
-- witness: t = {(2, 0, 1), (1, 0, 1)}, stored in that order: A returns 1, 2 and B returns 2, 1
-- argument: the query returns the rows the binding returns, which are the rows the bare
--   statement returns, and both leave the same table
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id, a) SELECT id, a FROM w ORDER BY id;
UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id, a;
