-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL reads the ORDER BY of a grouped select with a LIMIT or without one, and rejects A,
--   whose key `name` is not one value in each group (ERROR 1055). An ORDER BY without a LIMIT
--   changes no row the query returns, and the PostgreSQL frontend drops it unread: read that way
--   the pair is equivalent. The dialect reads it as MySQL does, and refuses a key it cannot show
--   to be one value in each group
-- witness: MySQL rejects A; B returns the teams

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team FROM staff GROUP BY team ORDER BY name;
SELECT team FROM staff GROUP BY team;
