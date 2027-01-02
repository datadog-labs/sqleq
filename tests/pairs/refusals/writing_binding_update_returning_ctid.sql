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
-- origin: a system column the statement sets, in the list of a binding that writes, is refused,
--   not lowered (docs/SOUNDNESS.md, "A `WITH` binding that writes" and #576): the list of an
--   UPDATE reads the row version the statement writes, and its ctid is that version's place,
--   not the place the row had
-- witness: t = {(1, 5, 1)}: A returns 0, no row of t as it was being at the place the UPDATE
--   returns, and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a WHERE b = 1 RETURNING ctid) SELECT count(*) FROM w JOIN t ON t.ctid = w.ctid;
WITH w AS (UPDATE t SET a = a WHERE b = 1 RETURNING id) SELECT count(*) FROM w JOIN t ON t.id = w.id;
