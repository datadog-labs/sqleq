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
-- origin: issue #583: a::numeric makes the $1 beside it a numeric and b / $1 an integer,
--   whichever comes first; the plan spells a::numeric and the promotion of b alike, and is told
--   the cast the query wrote by a mark on it
-- witness: t = {(1, 1, 3)}, $1 = 2: A returns 1 (3 / 2 is 1.5) and B returns no row (3 / 2 is
--   1)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT a FROM t WHERE a::numeric < $1 AND b / $1 > 1;
SELECT a FROM t WHERE b / $1 > 1 AND a::numeric < $1;
