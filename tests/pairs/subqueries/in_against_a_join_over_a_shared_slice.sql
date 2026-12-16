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
-- origin: issue #416: the table for a slice both sides hold had no key, so IN against a join was lost with the
--   slice in it
-- argument: run_id is the key of run, and a slice returns rows of its source, so no two of its rows hold one
--   run_id: the join returns a row of field once, as IN does
CREATE TABLE run (run_id int PRIMARY KEY, dag_id int NOT NULL, run_after timestamptz NOT NULL);
CREATE TABLE field (id int PRIMARY KEY, dag_id int NOT NULL, run_id int NOT NULL, body text);
SELECT id, body FROM field WHERE dag_id = $1
  AND run_id IN (SELECT run_id FROM run WHERE dag_id = $2 ORDER BY run_after DESC LIMIT $3);
SELECT f.id, f.body
  FROM (SELECT run_id FROM run WHERE dag_id = $2 ORDER BY run_after DESC LIMIT $3) k
  JOIN field f ON f.dag_id = $1 AND f.run_id = k.run_id;
