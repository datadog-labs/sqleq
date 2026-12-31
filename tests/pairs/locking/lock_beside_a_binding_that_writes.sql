-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: a row-locking clause beside a binding that writes is refused, not lowered
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"): it skips a row the statement has
--   itself written by the time it reaches the row, and when the binding runs is the
--   executor's choice
-- witness: t = {(1, 5, 1)}: A returns 1, the binding being run once the query is done, and B
--   returns no row, its subquery running the binding first; both leave (1, 6, 1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id) SELECT t.id FROM t WHERE t.b = 1 FOR UPDATE;
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id) SELECT t.id FROM t WHERE t.b = 1 AND (SELECT count(*) FROM w) >= 0 FOR UPDATE;
