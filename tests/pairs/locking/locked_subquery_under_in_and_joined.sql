-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #211: the same locked subquery under IN on one side and as a derived table the statement joins on
--   the other was refused, the lock clause being on another query node on each side
-- argument: both delete the rows of q whose id the subquery returns, and the subquery is the same query on both
--   sides. On PostgreSQL 17.11, q = ids 1 to 10 with the even ones ready, $1 = ready, $2 = 2: both delete 2,4, and
--   4,6 while another session holds FOR UPDATE on id 2
CREATE TABLE q (id int PRIMARY KEY, state text, created_at timestamptz);
DELETE FROM q WHERE id IN (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED);
DELETE FROM q USING (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED) AS v
 WHERE q.id = v.id;
