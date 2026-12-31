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
-- origin: issue #584: Postgres types an untyped $1 at its first use, as an array of what it is
--   compared with: a real[] in A and a double precision[] in B
-- witness: t = {(1, 0.1, 0.1 as a real)}, $1 = '{0.1}': A returns 1 and B returns no row (f
--   holds the real nearest 0.1, which is not 0.1 as a double precision)
CREATE TABLE t (id bigint PRIMARY KEY, r real, f double precision);
SELECT id FROM t WHERE r = ANY($1) AND f = ANY($1);
SELECT id FROM t WHERE f = ANY($1) AND r = ANY($1);
