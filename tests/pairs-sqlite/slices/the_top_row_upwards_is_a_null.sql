-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: to PostgreSQL the first row of an ascending order is the least value, and the two
--   are one plan; to SQLite it is a NULL where the column holds one
-- witness: team = {(1, 'a', NULL, NULL)}, staff = {(1, NULL, NULL, NULL, NULL, NULL),
--   (2, NULL, NULL, 5, NULL, NULL)}: A returns (1, NULL), B returns (1, 5)

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, (SELECT pay FROM staff ORDER BY pay LIMIT 1) FROM team;
SELECT id, (SELECT MIN(pay) FROM staff) FROM team;
