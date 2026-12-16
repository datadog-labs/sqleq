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
-- origin: issue #211: the locked subquery of a queue statement as a WITH binding, against the same one under IN
-- argument: the binding is the derived table it stands for, and both delete the rows of q whose id the one
--   subquery returns. On PostgreSQL 17.11 both delete 2,4, and 4,6 while another session holds a lock on id 2
CREATE TABLE q (id int PRIMARY KEY, state text, created_at timestamptz);
DELETE FROM q WHERE id IN (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED);
WITH c AS (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED)
DELETE FROM q USING c WHERE q.id = c.id;
