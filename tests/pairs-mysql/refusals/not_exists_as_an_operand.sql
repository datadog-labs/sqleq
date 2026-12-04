-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: the parser folds `NOT EXISTS (q)` into one node before it looks at the operator after
--   it, so it reads A's condition as `(NOT EXISTS (q)) IS NULL`, which never holds, and A as B.
--   MySQL's `NOT` takes the whole of `EXISTS (q) IS NULL`: `NOT ((EXISTS (q)) IS NULL)`, which
--   always holds, so A returns every team. The dialect refuses `NOT EXISTS (…)` as the operand
--   of another operator without parentheses, as it does any other condition
-- witness: team = {(1, a), (2, b)}, staff = {(10, NULL, 1, NULL, NULL)}: A returns 1 and 2,
--   B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team.id FROM team WHERE NOT EXISTS (SELECT 1 FROM staff WHERE staff.team = team.id) IS NULL;
SELECT team.id FROM team WHERE 1 = 0;
