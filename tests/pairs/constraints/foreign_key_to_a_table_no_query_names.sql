-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: issue #380: sqleq-fuzz drew rows for the tables the queries name and left the table they reference empty, so
--   Postgres refused every row of child and the pair was compared over an empty table
-- witness: parent = {(0, NULL)}, child = {(0, 0, 7), (1, 0, 7)}: A returns 7 twice, B once
CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE child (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER NOT NULL REFERENCES parent(id),
  v INTEGER
);
SELECT v FROM child;
SELECT DISTINCT v FROM child;
