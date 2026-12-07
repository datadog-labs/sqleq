-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: where MySQL reads a column off a key it converts the constant the column is compared
--   with to the column's type first, and several of its paths keep the converted constant where
--   the conversion changed it. For the greatest id under `BETWEEN 1.5 AND 2.5` it looks up the
--   last key up to 2.5 rounded, which is 3, finds that 3 is not between the bounds, and answers
--   that no row is; written as two comparisons, the same condition finds 2. The dialect reads a
--   constant against a column only where every such column of the pair holds it as written
-- witness: staff = {(2, NULL, NULL, NULL, NULL), (3, NULL, NULL, NULL, NULL)}: A returns NULL,
--   B returns 2

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT MAX(id) AS top FROM staff WHERE id BETWEEN 1.5 AND 2.5;
SELECT MAX(id) AS top FROM staff WHERE id >= 1.5 AND id <= 2.5;
