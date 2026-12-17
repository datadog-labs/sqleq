-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:parse
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- origin: issue #420: `end` is a name to MySQL, so B is SELECT 1 AS `end` FROM staff, a row for each
--   row of staff. The parser's statement loop stopped at the word and returned SELECT 1 with no
--   error, one plan with A, and the pair was proved. Read to its end, the text is one the parser
--   does not read: a parse error here, where no second parser says the text is MySQL's, and the
--   engine, which reads a side as the frontend does, does not run it
-- witness: staff = {}: A returns its one row, and B none

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT 1;
SELECT 1 end FROM staff;
