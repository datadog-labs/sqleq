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
-- origin: issue #583: Postgres types an untyped $1 at its first use, and reads a FROM clause
--   before the select list: $1 is an integer in A, from the division, and a numeric in B, from
--   the comparison in the derived table
-- witness: t = {(1, 1, 0.5)}, $1 = 3: A returns (1, 1) and B returns (1, 1.5)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT a, $1 / 2 FROM t WHERE n < $1;
SELECT a, $1 / 2 FROM (SELECT a, n FROM t WHERE n < $1) AS q;
