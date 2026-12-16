-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: the digits MySQL keeps of a quotient follow the scales of its dividend and its divisor,
--   which the check does not follow to a column: `ROUND` is read of a quotient of two numbers of
--   scale 0, and pay is a DECIMAL(10,2)
-- argument: `AVG(pay)` is `SUM(pay) / COUNT(pay)` to MySQL, to the last digit it keeps

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, ROUND(AVG(pay), 2) AS r FROM staff GROUP BY team;
SELECT team, ROUND(SUM(pay) / COUNT(pay), 2) AS r FROM staff GROUP BY team;
