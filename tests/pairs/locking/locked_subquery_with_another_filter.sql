-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #211: two locked subqueries in two places that are not the same subquery stay refused, the clause
--   being no more comparable than before
-- witness: q = {(1, 'a', NULL)}, $1 = 'a', $2 = 1: A deletes the row, the one whose state is 'a', and B deletes
--   nothing, no row having another state
CREATE TABLE q (id int PRIMARY KEY, state text, created_at timestamptz);
DELETE FROM q WHERE id IN (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED);
DELETE FROM q USING (SELECT id FROM q WHERE state <> $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED) AS v
 WHERE q.id = v.id;
