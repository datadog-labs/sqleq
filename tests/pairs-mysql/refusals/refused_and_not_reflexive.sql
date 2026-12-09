-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a pair the frontend refuses is still settled as `reflexive` when its two sides normalize to
--   one query, and that normalization is PostgreSQL's: to it "name" is the column, and the two sides
--   here are one query. To MySQL "name" is a string. The pair is refused for its quotient, which
--   it compares, and the reflexivity check must not be asked about a pair written in MySQL
-- witness: staff = {(2, 'ann', NULL, NULL, NULL)}: A returns 'name', and B returns 'ann'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT "name" FROM staff WHERE id / 2 = 1;
SELECT name FROM staff WHERE id / 2 = 1;
