-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent-unordered
-- expect frontend: emit-reflexive-unordered
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: proved-literal-unordered
-- origin: issues #473 and #474: two sides that sort by two columns are one plan, and one list
--   only where the two columns order the rows alike
-- witness: staff = {(1, 'b', 1, 1.00, NULL), (2, 'a', 1, 1.00, NULL)}: A returns 1, 2 and B
--   returns 2, 1
-- argument: both are the rows of staff, sorted

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, name FROM staff ORDER BY id;
SELECT id, name FROM staff ORDER BY name;
