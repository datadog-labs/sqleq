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
-- origin: issue #380: the queries name child and parent, and parent references a table they do not name. It was left
--   empty, so neither table kept a row; and child, drawn first by its name, has to be loaded last. The issue's own pair
--   over this DDL (v against DISTINCT v) is one sqleq-cvc5 does not answer in its budget, so the difference is in a column
-- witness: grandparent = {(0), (1)}, parent = {(0, 1)}, child = {(0, 0, 7)}: A returns (7, 1) and B returns (7, 0)
CREATE TABLE grandparent (id INTEGER PRIMARY KEY);
CREATE TABLE parent (id INTEGER PRIMARY KEY, g INTEGER NOT NULL REFERENCES grandparent(id));
CREATE TABLE child (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER NOT NULL REFERENCES parent(id),
  v INTEGER
);
SELECT c.v, p.g FROM child c JOIN parent p ON p.id = c.parent_id;
SELECT c.v, p.id FROM child c JOIN parent p ON p.id = c.parent_id;
