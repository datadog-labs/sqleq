-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL reads TRUE as a key of ORDER BY as a constant, and 1 there as the first select
--   item. Where a value is read the dialect writes TRUE as 1, so it refuses TRUE as a key
-- witness: staff = {(1, 'zed', NULL, NULL, NULL), (2, 'amy', NULL, NULL, NULL)}: A returns
--   ('zed', 1), B returns ('amy', 2)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT name, id FROM staff ORDER BY TRUE, id LIMIT 1;
SELECT name, id FROM staff ORDER BY 1, id LIMIT 1;
