-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: a CHECK that compares strings with no string column among them, which MySQL stores
--   as _utf8mb4'…' literals and compares under utf8mb4_0900_ai_ci, without case: left out
--   sqleq-cvc5's row breaks the CHECK, which the plan lacks, and MySQL refuses it: a candidate,
--   not a model (#462)
-- witness: staff = {(1, 'a', 1, NULL, NULL)}: MySQL takes the row, A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (CASE WHEN team > 0 THEN 'pos' ELSE 'neg' END = 'POS')
);
SELECT id FROM staff;
SELECT id FROM staff WHERE 1 = 0;
