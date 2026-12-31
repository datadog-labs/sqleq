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
--   A, from f, and as a numeric in B, from 0.1; a float sum rounds where a numeric one does not
-- witness: t = {(1, 0, 0, 0.3)}, $1 = 0.2: A returns 1 (0.2 + 0.1 is 0.30000000000000004 as a
--   float) and B returns no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, f double precision, g double precision);
SELECT id FROM t WHERE f < $1 AND $1 + 0.1 > g;
SELECT id FROM t WHERE $1 + 0.1 > g AND f < $1;
