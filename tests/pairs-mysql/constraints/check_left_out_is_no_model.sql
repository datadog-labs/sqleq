-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: issue #462: the CHECK is left out of the plan, and sqleq-cvc5 answered `model` with a
--   row of staff whose team is 0 or NULL, which MySQL refuses; the plan now says what it lacks,
--   and a model with a row of staff is a candidate
-- argument: MySQL compares the two literals with 'POS' under utf8mb4_0900_ai_ci, without case,
--   so the CHECK holds exactly of a row with team > 0, and the filter keeps every row the table
--   can hold

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (CASE WHEN team > 0 THEN 'pos' ELSE 'neg' END = 'POS')
);
SELECT id FROM staff WHERE team > 0;
SELECT id FROM staff;
