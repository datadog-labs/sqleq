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
-- origin: issue #582: the binding c types $1 as a numeric in A and nothing does in B, where the
--   division makes it an integer; without the binding the two are one tree, and the pair was
--   settled as one query written twice
-- witness: t = {(1, 1, 0.5)}, $1 = 3: A returns 1.5 and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
WITH c AS (SELECT id FROM t WHERE n < $1) SELECT $1 / 2 FROM t;
SELECT $1 / 2 FROM t;
