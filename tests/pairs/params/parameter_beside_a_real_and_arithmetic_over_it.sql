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
-- origin: issue #584: r * 2 is a double precision, since Postgres has no real * integer, so $1
--   is a real in A and a double precision in B; the plan has one type for the two
-- witness: t = {(1, 0.05)}, $1 = 0.1000000015: A returns no row (as a real $1 rounds to what r
--   * 2 is) and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, r real);
SELECT id FROM t WHERE r < $1 AND r * 2 < $1;
SELECT id FROM t WHERE r * 2 < $1 AND r < $1;
