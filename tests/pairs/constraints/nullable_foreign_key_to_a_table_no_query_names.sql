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
-- origin: issue #380: with a nullable reference only the rows that drew NULL for it were accepted, so a pair that differs
--   on the rows holding a reference had no counterexample, and nothing said so
-- witness: parent = {(0, NULL)}, child = {(0, 0, 7), (1, 0, 7)}: A returns 7 twice, B once
CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT);
CREATE TABLE child (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER REFERENCES parent(id),
  v INTEGER
);
SELECT v FROM child WHERE parent_id IS NOT NULL;
SELECT DISTINCT v FROM child WHERE parent_id IS NOT NULL;
