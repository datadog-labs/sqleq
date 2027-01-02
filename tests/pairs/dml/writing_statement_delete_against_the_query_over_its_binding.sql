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
-- origin: a statement that writes and returns rows is the query over a binding that is that
--   statement: the table it leaves and the rows it returns (docs/SOUNDNESS.md, "Several
--   statements that write")
-- argument: the query reads two columns of the rows the binding returns whole
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
DELETE FROM t WHERE b = 1 RETURNING id, a;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING *) SELECT id, a FROM w;
