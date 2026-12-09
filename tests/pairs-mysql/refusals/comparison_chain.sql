-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL groups `team = id = 1` from the left, as `(team = id) = 1`. The dialect reads a
--   condition that is an operand of another operator only in parentheses, and does not lean on
--   how the parser groups the chain
-- witness: staff = {(2, 'bo', 2, NULL, NULL)}: A returns 2, B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE team = id = 1;
SELECT id FROM staff WHERE team = (id = 1);
