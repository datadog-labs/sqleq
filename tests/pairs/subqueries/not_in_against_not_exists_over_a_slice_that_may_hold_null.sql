-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #416, the control: the slice's column is nullable, so the table that stands for it keeps it
--   nullable and the pair stays unproved
-- witness: run = {(1, NULL, 7, t)}, field = {(1, 5, 9, 'x')}, $1 = 5, $2 = 7, $3 = 1: the slice is {NULL}, so
--   NOT IN is NULL and A deletes nothing, while NOT EXISTS holds and B deletes the row
CREATE TABLE run (run_id int PRIMARY KEY, alt_id int, dag_id int NOT NULL, run_after timestamptz NOT NULL);
CREATE TABLE field (id int PRIMARY KEY, dag_id int NOT NULL, run_id int NOT NULL, body text);
DELETE FROM field WHERE dag_id = $1
  AND NOT run_id IN (SELECT alt_id FROM run WHERE dag_id = $2 ORDER BY run_after DESC LIMIT $3);
DELETE FROM field f WHERE f.dag_id = $1
  AND NOT EXISTS (SELECT 1 FROM (SELECT alt_id FROM run WHERE dag_id = $2 ORDER BY run_after DESC LIMIT $3) k
                  WHERE k.alt_id = f.run_id);
