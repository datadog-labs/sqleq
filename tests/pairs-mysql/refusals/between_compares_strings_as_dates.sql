-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: BETWEEN with a DATE among its three operands compares all of them as dates and times to
--   MySQL, the two strings too. Compared one pair at a time, as PostgreSQL reads it, '2024-01-05'
--   >= '2024-1-04' is false, as it is in B, and the pair is equivalent
-- witness: staff = {(1, NULL, NULL, NULL, 2024-01-05)}: A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE '2024-01-05' BETWEEN '2024-1-04' AND joined;
SELECT id FROM staff WHERE joined >= '2024-01-05' AND '2024-1-04' <= '2024-01-05';
