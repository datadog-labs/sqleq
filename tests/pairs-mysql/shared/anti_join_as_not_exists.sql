-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the MySQL dialect on a pair both dialects read alike: an anti-join written two ways
-- argument: team.id is the primary key, so it is never NULL in a matched row: the left join keeps a staff
--   row with `t.id IS NULL` exactly when no team matches it, and keeps it once

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.id FROM staff s LEFT JOIN team t ON s.team = t.id WHERE t.id IS NULL;
SELECT s.id FROM staff s WHERE NOT EXISTS (SELECT 1 FROM team t WHERE t.id = s.team);
