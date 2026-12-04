-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: to MySQL text in double quotes is a string (ANSI_QUOTES is off by default); to PostgreSQL it
--   is a name, and the pair does not prepare there
-- argument: `"ann"` and `'ann'` are the same string

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE name = "ann";
SELECT id FROM staff WHERE name = 'ann';
