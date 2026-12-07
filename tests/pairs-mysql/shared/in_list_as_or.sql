-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the MySQL dialect on a pair both dialects read alike: an IN-list against the OR it abbreviates
-- argument: `team IN (1, 2)` is defined as `team = 1 OR team = 2`

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE team IN (1, 2);
SELECT id FROM staff WHERE team = 1 OR team = 2;
