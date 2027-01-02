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
-- origin: issue #584: Postgres types an untyped $1 at its first use, as a real in A and as a
--   double precision in B; the plan has one type for the two, an opaque float, and both provers
--   proved the pair
-- witness: t = {(1, 0, 0.1)}, $1 = 0.1: A returns 1 (0.1 as a real is above 0.1 as a double
--   precision) and B returns no row
CREATE TABLE t (id bigint PRIMARY KEY, r real, f double precision);
SELECT id FROM t WHERE r < $1 AND f < $1;
SELECT id FROM t WHERE f < $1 AND r < $1;
