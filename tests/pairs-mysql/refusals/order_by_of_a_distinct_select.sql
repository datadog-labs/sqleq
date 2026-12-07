-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL rejects an ORDER BY of a SELECT DISTINCT that reads a column the select list does
--   not hold, with a LIMIT or without one (ERROR 3065). Without a LIMIT the PostgreSQL frontend
--   drops the ORDER BY unread, and read that way the pair is equivalent. The dialect reads it as
--   MySQL does
-- witness: MySQL rejects A; B returns the teams

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT DISTINCT team FROM staff ORDER BY name;
SELECT DISTINCT team FROM staff;
