-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL shows the quotient of a DECIMAL(10,2) to six places, the dividend's scale and four
--   more, and the frontend does not follow a DECIMAL's scale to its column, so it reads a quotient
--   only of a number of scale 0. Equivalent to MySQL, which computes AVG(x) as SUM(x) / COUNT(x):
--   the day a quotient of a DECIMAL is read, this pin moves
-- argument: AVG(pay) is SUM(pay) / COUNT(pay) to MySQL, to the last digit it keeps

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, AVG(pay) AS v FROM staff GROUP BY team;
SELECT team, SUM(pay) / COUNT(pay) AS v FROM staff GROUP BY team;
