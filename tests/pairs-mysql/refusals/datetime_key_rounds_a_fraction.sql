-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a DATETIME keeps no digit of a second's fraction, and where MySQL looks a date and time
--   up by a key on such a column it rounds it to the column's digits first: `00:00:00.5` is looked
--   up as `00:00:01`, and the row of that second is returned as equal. A range over the same
--   constant is compared exactly. The dialect reads a date and time against a column only where
--   it has no more digits of a second than the column keeps
-- witness: visit = {(1, NULL, 2020-01-01 00:00:01)}: A returns 1, B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE visit (id INT PRIMARY KEY, staff INT, seen DATETIME, KEY (seen));
SELECT id FROM visit WHERE seen = TIMESTAMP '2020-01-01 00:00:00.5';
SELECT id FROM visit WHERE seen >= TIMESTAMP '2020-01-01 00:00:00.5' AND seen <= TIMESTAMP '2020-01-01 00:00:00.5';
