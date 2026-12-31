-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #583: an untyped argument of sqrt is a double precision, so $1 is one in both
--   statements, where the plan typed it as an integer from a < $1, to which a < $1 is a <= $1 -
--   1
-- witness: t = {(1, 2, 0)}, $1 = 2.5: A returns 2 and B returns no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT a FROM t WHERE sqrt($1) > 0 AND a < $1;
SELECT a FROM t WHERE sqrt($1) > 0 AND a <= $1 - 1;
