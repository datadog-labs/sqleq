-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL drops a `+` before a value as it reads the text, so the key `+2` is the number 2:
--   the second select item. To PostgreSQL `+2` is an expression, a constant that sorts nothing. The
--   dialect refuses the sign
-- witness: staff = {(1, NULL, 2, NULL, NULL), (2, NULL, 1, NULL, NULL)}: A sorts by team and
--   returns (2, 1); B sorts by id and returns (1, 2)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, team FROM staff ORDER BY +2, id LIMIT 1;
SELECT id, team FROM staff ORDER BY id LIMIT 1;
