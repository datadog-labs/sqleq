-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #315: x NOT IN (..) and NOT x IN (..) over the rows of unnest were two symbols, <> ALL
--   and the negation of = ANY, and no prover matched them
-- argument: Postgres reads x NOT IN (..) as NOT (x IN (..)), and DISTINCT does not change which
--   values the subquery returns. Postgres 17 returns ids 2 and 5 for both on
--   t = {(1, 'a', 1), (2, 'b', 1), (3, NULL, 1), (4, 'c', 2), (5, 'c', 1)}, $1 = 1, $2 = '{a,a}'
CREATE TABLE t (id int PRIMARY KEY, name text, grp int);
SELECT id FROM t WHERE grp = $1 AND name NOT IN (SELECT unnest($2::text[]));
SELECT id FROM t WHERE grp = $1 AND NOT name IN (SELECT DISTINCT unnest($2::text[]));
