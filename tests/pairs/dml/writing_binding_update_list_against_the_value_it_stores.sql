-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: a query under a WITH binding that writes is two goals, the table the binding leaves
--   and the rows the query returns, the binding being the rows it returns
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"). The list of an UPDATE returns
--   what the statement stores
-- argument: both update the rows whose b is 1, and a row the first returns holds the 0 it stored
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING a) SELECT a FROM w;
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING id) SELECT 0 FROM w;
