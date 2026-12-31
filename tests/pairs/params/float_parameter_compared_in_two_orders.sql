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
-- origin: issue #583: Postgres types an untyped $1 at its first use, as a double precision in
--   A, which compares the literal as the float nearest to it, and as a numeric in B, which
--   compares the two exactly
-- witness: t = {(1, 0, 0, 0)}, $1 = 0.10000000000000001: A returns no row and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, f double precision, g double precision);
SELECT id FROM t WHERE f < $1 AND $1 > 0.1000000000000000001;
SELECT id FROM t WHERE $1 > 0.1000000000000000001 AND f < $1;
