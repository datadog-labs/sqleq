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
-- origin: issue #416: sqleq-solver's table for a slice both sides hold had every column nullable, so NOT IN
--   against NOT EXISTS was lost with the slice in it and proved with the slice taken out
-- argument: run_id is NOT NULL in run and in field, so the slice holds no NULL and the operand is none: NOT IN
--   and NOT EXISTS select the same rows
CREATE TABLE run (run_id int PRIMARY KEY, dag_id int NOT NULL, run_after timestamptz NOT NULL);
CREATE TABLE field (id int PRIMARY KEY, dag_id int NOT NULL, run_id int NOT NULL, body text);
DELETE FROM field WHERE dag_id = $1
  AND NOT run_id IN (SELECT run_id FROM run WHERE dag_id = $2 ORDER BY run_after DESC LIMIT $3);
DELETE FROM field f WHERE f.dag_id = $1
  AND NOT EXISTS (SELECT 1 FROM (SELECT run_id FROM run WHERE dag_id = $2 ORDER BY run_after DESC LIMIT $3) k
                  WHERE k.run_id = f.run_id);
