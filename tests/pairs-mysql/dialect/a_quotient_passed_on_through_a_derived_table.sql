-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: MySQL keeps more digits of a quotient than it shows, and a query reads the ones it kept
--   or the ones it stored depending on how MySQL runs it. Shown as it is, a quotient is the same
--   wherever MySQL computes it: rounded to its scale once or twice, it is rounded alike. Here the
--   derived table passes the quotient on and filters on another column
-- argument: both sides return id and id / team of the rows past id 1; the derived table is the
--   same rows

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT x.id, x.q FROM (SELECT id, id / team AS q FROM staff) x WHERE x.id > 1;
SELECT id, id / team AS q FROM staff WHERE id > 1;
