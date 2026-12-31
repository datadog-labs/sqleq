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
-- origin: a binding that writes and is called as its target is refused, not lowered
--   (docs/SOUNDNESS.md, "A `WITH` binding that writes"): inside the binding the name is
--   the table's, and in the query around it the binding's
-- witness: t = {(1, 5, 1), (2, 6, 2)}: A returns 1, the rows of the binding, and B returns 2,
--   the rows of the table as it was
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH t AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT count(*) FROM t;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT count(*) FROM t;
