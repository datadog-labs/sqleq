-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL's `LIMIT offset, count`. Not read yet: the dialect refuses it and names the spelling it
--   reads
-- argument: `LIMIT 1, 2` is `LIMIT 2 OFFSET 1`, and id, the primary key, orders the rows totally

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff ORDER BY id LIMIT 1, 2;
SELECT id FROM staff ORDER BY id LIMIT 2 OFFSET 1;
