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
-- origin: issue #583: Postgres types an untyped $1 at its first use, the comparison with n in
--   A, a numeric, and the division in B, an integer, whose / truncates; the plan typed $1 as a
--   numeric for both and both provers proved the pair
-- witness: t = {(1, 1, 0.5)}, $1 = 3: A returns 1 (3 / 2 is 1.5) and B returns no row (3 / 2 is
--   1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT a FROM t WHERE n < $1 AND $1 / 2 > a;
SELECT a FROM t WHERE $1 / 2 > a AND n < $1;
