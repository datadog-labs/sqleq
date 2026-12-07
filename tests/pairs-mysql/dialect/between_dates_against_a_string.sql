-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: BETWEEN compares a string with two dates as dates, each as <= compares it. With a value
--   that is no date among the three MySQL compares all of them as dates and times, and that is
--   refused
-- argument: '2024-01-05' BETWEEN a AND b is a <= '2024-01-05' AND b >= '2024-01-05' where a and b
--   are dates, and the string a date written out

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE '2024-01-05' BETWEEN joined AND joined + INTERVAL 6 DAY;
SELECT id FROM staff WHERE joined <= '2024-01-05' AND joined + INTERVAL 6 DAY >= '2024-01-05';
