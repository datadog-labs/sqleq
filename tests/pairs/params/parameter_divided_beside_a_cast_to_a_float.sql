-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #584: Postgres types an untyped $1 at its first use, as a double precision in
--   A, from the cast, and as an integer in B, from the division, which truncates; under an
--   inferring catalog the cast is a function whose result the plan gives no class, so $1 was not
--   read as beside a float
-- witness: t = {(1, 1, 3)}, $1 = 2: A returns 1 (3 / 2 is 1.5) and B returns no row (3 / 2 is
--   1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT id FROM t WHERE a::double precision < $1 AND b / $1 > 1;
SELECT id FROM t WHERE b / $1 > 1 AND a::double precision < $1;
