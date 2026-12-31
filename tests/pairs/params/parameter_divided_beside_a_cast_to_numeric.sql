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
-- origin: issue #583: a::numeric makes the $1 beside it a numeric and so does n, whichever
--   comes first, and the division is a numeric's in both; the cast the query wrote is told from
--   the promotion a / $1 would be
-- argument: n < $1 is $1 > n, and $1 is a numeric in both statements, so the two select lists
--   divide the same two numerics
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT a::numeric / $1 FROM t WHERE n < $1;
SELECT a::numeric / $1 FROM t WHERE $1 > n;
