-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL compares a DATE column with a string constant as dates. The dialect reads a date
--   written out, YYYY-MM-DD, as the typed literal of it, and refuses other text, which MySQL reads
--   as a date by rules of its own
-- argument: '2024-01-05' is the date DATE '2024-01-05' when MySQL converts it for the comparison

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined = '2024-01-05';
SELECT id FROM staff WHERE joined = DATE '2024-01-05';
