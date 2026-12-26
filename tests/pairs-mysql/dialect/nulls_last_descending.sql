-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: unsupported
-- origin: MySQL sorts a NULL below every value, so a descending order puts it last; PostgreSQL puts it
--   first, and read as PostgreSQL the pair is not equivalent
-- argument: in MySQL `ORDER BY team DESC` already places the rows with a NULL team last, which is all
--   the added leading key says; the rest of the order is the same, and id breaks every tie

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff ORDER BY team DESC, id LIMIT 1;
SELECT id FROM staff ORDER BY CASE WHEN team IS NULL THEN 1 ELSE 0 END, team DESC, id LIMIT 1;
