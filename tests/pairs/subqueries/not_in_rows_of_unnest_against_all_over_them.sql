-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #315: NOT IN over the rows of unnest was refused, and <> ALL over the same subquery too
-- argument: NOT IN (subquery) is <> ALL (subquery), DISTINCT does not change which values the subquery
--   returns, and AND commutes. Postgres 17 returns ids 2 and 5 for both on
--   t = {(1, 'a', 1), (2, 'b', 1), (3, NULL, 1), (4, 'c', 2), (5, 'c', 1)}, $1 = '{a,a}', $2 = 1, and
--   ids 1, 2, 3 and 5 for both when $1 is NULL
CREATE TABLE t (id int PRIMARY KEY, name text, grp int);
SELECT id FROM t WHERE name NOT IN (SELECT unnest($1::text[])) AND grp = $2;
SELECT id FROM t WHERE grp = $2 AND name <> ALL (SELECT DISTINCT unnest($1::text[]));
