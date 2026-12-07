-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a whole number past a BIGINT and below 2^64 is an unsigned integer to MySQL, and IN over
--   a list that is not all constants compares it with a signed value by its bits: -1 is IN
--   (18446744073709551615). To PostgreSQL the literal is a numeric no INT equals. The dialect
--   refuses a literal of that range
-- witness: staff = {(1, NULL, -1, NULL, NULL)}: A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE team IN (18446744073709551615, id);
SELECT id FROM staff WHERE team = id;
