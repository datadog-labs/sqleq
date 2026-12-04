-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the MySQL dialect reads COALESCE and CASE over values of one kind, here two strings
-- argument: COALESCE(name, 'none') is name where name is not NULL and 'none' where it is

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, COALESCE(name, 'none') AS shown FROM staff;
SELECT id, CASE WHEN name IS NULL THEN 'none' ELSE name END AS shown FROM staff;
