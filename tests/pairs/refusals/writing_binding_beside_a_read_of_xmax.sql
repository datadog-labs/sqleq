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
-- origin: a read of xmax beside a binding that writes is refused, not lowered
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"): the write stamps it on the row version
--   it replaces, which the query around the binding still reads once the binding has run
-- witness: t = {(1, 10, 1), (2, 20, 2)}, rows nothing has written since they were inserted:
--   A returns 1 and B returns 2, the row each binding wrote; both leave the table as it was
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a WHERE b = 1 RETURNING id) SELECT t.id FROM t WHERE (SELECT count(*) FROM w) >= 0 AND t.xmax <> 0;
WITH w AS (UPDATE t SET a = a WHERE b = 2 RETURNING id) SELECT t.id FROM t WHERE (SELECT count(*) FROM w) >= 0 AND t.xmax <> 0;
