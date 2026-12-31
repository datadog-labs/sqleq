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
-- origin: issue #584: Postgres types an untyped $1 at its first use, as a double precision in A
--   and as a real in B; under an inferring catalog each cast is a function whose result the plan
--   gives no class
-- witness: t = {(1, 16777216, 0)}, $1 = 16777217: A returns 1 and B returns no row (a real
--   holds 16777216, not 16777217)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT id FROM t WHERE a::double precision < $1 AND b::real < $1;
SELECT id FROM t WHERE b::real < $1 AND a::double precision < $1;
