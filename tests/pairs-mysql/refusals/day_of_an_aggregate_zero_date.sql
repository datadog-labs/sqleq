-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: where MIN takes the zero date a column holds, DATE of it is NULL on some of MySQL's
--   paths, here a query without GROUP BY, and the date on others; MIN of it alone is the date. The
--   dialect refuses DATE of the value of MIN or MAX
-- witness: staff = {(1, NULL, 1, NULL, 0000-00-00)}, the date put there by INSERT IGNORE: A returns
--   NULL, B 0000-00-00

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT DATE(MIN(joined)) AS d FROM staff;
SELECT MIN(joined) AS d FROM staff;
