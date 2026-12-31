-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #584: two columns of one type make $1 that type whichever comes first
-- argument: the two conjuncts in the other order, and $1 is a double precision in both
CREATE TABLE t (id bigint PRIMARY KEY, f double precision, g double precision);
SELECT id FROM t WHERE f < $1 AND g < $1;
SELECT id FROM t WHERE g < $1 AND f < $1;
