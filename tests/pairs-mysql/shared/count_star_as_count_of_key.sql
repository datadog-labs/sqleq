-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the MySQL dialect on a pair both dialects read alike: COUNT(*) against COUNT of a column that
--   is never NULL, which the dialect reads from PRIMARY KEY
-- argument: staff.id is the primary key, so no row has it NULL and COUNT(id) counts every row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, COUNT(*) AS n FROM staff GROUP BY team;
SELECT team, COUNT(id) AS n FROM staff GROUP BY team;
