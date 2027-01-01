-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: a statement that returns no rows beside one that returns rows is refused, not lowered
--   (docs/SOUNDNESS.md, "Several statements that write"): the rows a statement returns are a
--   goal both must have
-- witness: t = {(1, 5, 1)}: A returns 1 and B returns no row; both leave (1, 0, 1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING id) SELECT id FROM w;
UPDATE t SET a = 0 WHERE b = 1;
