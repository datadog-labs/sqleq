-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the MySQL dialect on a pair both dialects read alike: an inner join with its sides swapped
-- argument: an inner join does not depend on the order of its sides, nor `=` on the order of its operands

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.name, t.title FROM staff s JOIN team t ON s.team = t.id;
SELECT s.name, t.title FROM team t INNER JOIN staff s ON t.id = s.team;
