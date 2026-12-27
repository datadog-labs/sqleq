-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: an aggregate with no GROUP BY returns one row, and an OFFSET of 1 skips it: LIMIT 1
--   of one row is that row only where nothing is skipped (#490)
-- witness: staff = {}: A returns nothing, B returns 0

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT COUNT(pay) FROM staff LIMIT 1 OFFSET 1;
SELECT COUNT(pay) FROM staff LIMIT 1;
