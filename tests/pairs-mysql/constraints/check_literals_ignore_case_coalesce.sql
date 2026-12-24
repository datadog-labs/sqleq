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
--   MySQL takes sqleq-cvc5's row, but the plan lacks the CHECK, so it is a candidate, not a
--   model (#462)
-- witness: staff = {(1, 'a', 0, NULL, NULL)}: MySQL takes the row, A returns nothing, B 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (COALESCE(NULL, 'a') = 'A' OR team > 0)
);
SELECT id FROM staff WHERE team > 0 OR team IS NULL;
SELECT id FROM staff;
