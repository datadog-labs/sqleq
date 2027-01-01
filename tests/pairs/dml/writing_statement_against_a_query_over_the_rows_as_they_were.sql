-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- origin: a statement that returns the rows it leaves is no query over the table as it was
--   beside a binding that is that statement (docs/SOUNDNESS.md, "Several statements that write")
-- witness: t = {(1, 5, 1)}: A returns (1, 5), the row as it was, and B returns (1, 6); both
--   leave (1, 6, 1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id) SELECT t.id, t.a FROM t, w WHERE w.id = t.id;
UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id, a;
