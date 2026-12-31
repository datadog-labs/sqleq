-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #583: Postgres types an untyped $1 at its first use, as a double precision in
--   A, where sqrt reads it first, and as a numeric in B, where the derived table does; sqrt of
--   the two differs in its last digits, and = tells them apart
-- witness: t = {(1, 1, 0.5)}, $1 = 2: A returns 1.4142135623730951 and B returns
--   1.414213562373095
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT sqrt($1) FROM t WHERE n < $1;
SELECT sqrt($1) FROM (SELECT n FROM t WHERE n < $1) AS q;
