-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #211: a lock clause with an OF list on the same subquery in two places stays refused. The list
--   names an alias, and the plans the subqueries are compared by do not hold it
-- argument: with no other transaction running the clause locks nothing anyone waits on, and both delete the rows
--   of q whose id the one subquery returns
CREATE TABLE q (id int PRIMARY KEY, state text, created_at timestamptz);
DELETE FROM q WHERE id IN (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE OF q SKIP LOCKED);
DELETE FROM q USING (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE OF q SKIP LOCKED) AS v
 WHERE q.id = v.id;
