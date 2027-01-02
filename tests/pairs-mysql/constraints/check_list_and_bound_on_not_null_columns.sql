-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect cvc5-bounded: model
-- cvc5-bound: 3
-- origin: issue #603: no value of the generated domains passes a CHECK list or a CHECK bound on a
--   NOT NULL column, so the table was empty on every trial and the pair had no counterexample
-- witness: gadget = {(1, 'on', 10)}: A returns the row, B nothing

CREATE TABLE gadget (
  id INT PRIMARY KEY,
  state VARCHAR(8) NOT NULL CHECK (state IN ('on', 'off')),
  level INT NOT NULL CHECK (level >= 10)
);
SELECT id FROM gadget;
SELECT id FROM gadget WHERE level > 10;
