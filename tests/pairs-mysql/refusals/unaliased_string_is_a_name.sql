-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL names a select item with no alias after its text: the string 'team' is the column
--   team, and `ORDER BY team` sorts by it, a constant. PostgreSQL gives the item no name a query
--   can say, and sorts by the column of staff. The dialect refuses a string, NULL, TRUE or FALSE as
--   a select item without an alias
-- witness: staff = {(1, NULL, 2, NULL, NULL), (2, NULL, 1, NULL, NULL)}: A sorts by the string and
--   then by id, and returns (1, 'team'); B sorts by the column, and returns (2, 'team')

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, 'team' FROM staff ORDER BY team, id LIMIT 1;
SELECT id, 'team' AS label FROM staff ORDER BY team, id LIMIT 1;
