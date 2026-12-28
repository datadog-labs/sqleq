-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: with no GROUP BY there is a group where there is no row, and the column is NULL in
--   it: it is not the value WHERE holds it to, and no key of the group
-- witness: staff = {}: A returns (NULL, 0) and B returns ('ann', 0)

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  code TEXT UNIQUE
);
SELECT name, COUNT(*) FROM staff WHERE name = 'ann';
SELECT 'ann', COUNT(*) FROM staff WHERE name = 'ann';
