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
-- origin: a query whose text does not say how many columns it returns, under a binding that
--   writes, is refused, not lowered (docs/SOUNDNESS.md, "A `WITH` binding that writes")
-- witness: t = {(1, 5, 1)}: A returns (1, 5, 1), three columns, and B returns (1, 1, 5, 1), four
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT * FROM w JOIN t USING (id);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT * FROM w JOIN t ON t.id = w.id;
