-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #416, the control: the slice's column is no key of its source, so the table that stands for it
--   has none and the pair stays unproved. sqleq-cvc5 reads the two slices as that table too, and finds no
--   database over it in a minute: a timeout is never pinned, so there is no cvc5 line
-- witness: run = {(1, 9, t), (2, 9, t)}, field = {(1, 5, 9, 'x')}, $1 = 5, $2 = 2: the slice holds 9 twice, so
--   A returns the row of field once and B twice
CREATE TABLE run (run_id int PRIMARY KEY, dag_id int NOT NULL, run_after timestamptz NOT NULL);
CREATE TABLE field (id int PRIMARY KEY, dag_id int NOT NULL, run_id int NOT NULL, body text);
SELECT id, body FROM field WHERE dag_id = $1
  AND run_id IN (SELECT dag_id FROM run ORDER BY run_after DESC LIMIT $2);
SELECT f.id, f.body
  FROM (SELECT dag_id FROM run ORDER BY run_after DESC LIMIT $2) k
  JOIN field f ON f.dag_id = $1 AND f.run_id = k.dag_id;
