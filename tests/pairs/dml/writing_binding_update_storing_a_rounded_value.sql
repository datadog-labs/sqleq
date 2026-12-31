-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The list of an UPDATE returns
--   what is stored, not what is assigned
-- witness: t = {(1, 0, 1)}: A returns 3, which is what an integer column stores of 2.5, and B
--   returns 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = 2.5 WHERE b = 1 RETURNING a) SELECT a FROM w;
WITH w AS (UPDATE t SET a = 2 WHERE b = 1 RETURNING id) SELECT 2 FROM w;
