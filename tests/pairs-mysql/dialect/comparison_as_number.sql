-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: to MySQL a comparison is the integer 1 or 0, or NULL, where a value is read. The
--   dialect writes it out as CASE WHEN c THEN 1 WHEN NOT (c) THEN 0 ELSE NULL END
-- argument: `(team = 1) = 1` is true where team = 1 is, false where it is false and NULL where it is
--   NULL

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE (team = 1) = 1;
SELECT id FROM staff WHERE team = 1;
