-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: compared with a DATETIME, a date written out in a string is its midnight to MySQL, and a
--   date and a time written out is that time
-- argument: '2024-01-05' is TIMESTAMP '2024-01-05 00:00:00' where MySQL compares it with a DATETIME

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE visit (id INT PRIMARY KEY, staff INT, at DATETIME);
SELECT id FROM visit WHERE at >= '2024-01-05' AND at < '2024-01-06';
SELECT id FROM visit WHERE at >= TIMESTAMP '2024-01-05 00:00:00' AND at < TIMESTAMP '2024-01-06 00:00:00';
