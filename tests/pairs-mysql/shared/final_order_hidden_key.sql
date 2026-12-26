-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: issue #474: both sides sort by a column neither returns. The plan carries it as a
--   column after the ones each side returns, so a proof of it is a proof of the list
-- argument: WHERE true keeps every row, and both sides sort by staff.joined

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, name FROM staff ORDER BY joined;
SELECT id, name FROM staff WHERE true ORDER BY staff.joined;
