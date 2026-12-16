-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL keeps nine digits of id / 22 and shows four. A rounds the nine. B's `SELECT
--   DISTINCT` makes MySQL write the derived table first, at four digits, and round those: read as
--   one function of id on both sides, the pair is equivalent (id is a key, so DISTINCT drops
--   nothing). `ROUND` is read of a division written in the call, and refused of a quotient a column
--   holds
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}: A returns (1, 0.045), of 0.045454545, and B (1,
--   0.046), of 0.0455

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, ROUND(id / 22, 3) AS r FROM staff;
SELECT x.id, ROUND(x.q, 3) AS r FROM (SELECT DISTINCT id, id / 22 AS q FROM staff) x;
