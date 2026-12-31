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
-- origin: a DELETE in one statement's binding and an UPDATE in the other's is refused, not
--   lowered (docs/SOUNDNESS.md, "A `WITH` binding that writes")
-- witness: t = {(1, 5, 1)}: both return 1; A leaves no row and B leaves (1, 0, 1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id) SELECT id FROM w;
WITH w AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING id) SELECT id FROM w;
