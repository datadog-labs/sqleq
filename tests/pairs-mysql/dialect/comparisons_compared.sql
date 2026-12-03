-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: two comparisons compared as the integers they are: equal where both hold or both do
--   not, NULL where either is NULL
-- argument: where neither is NULL the two integers are equal exactly where the two conditions are
--   both true or both false; where one is NULL, A is NULL and B is NULL or false

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE (pay > 100) = (team > 1);
SELECT id FROM staff WHERE (pay > 100 AND team > 1) OR (pay <= 100 AND team <= 1);
