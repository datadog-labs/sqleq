-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: an OFFSET inside EXISTS skips rows that the test would have found
-- witness: team = {(1, 'a', NULL, NULL)}, staff = {(1, 'x', NULL, NULL, NULL, NULL)}: A returns
--   nothing, B returns 'x'

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT name FROM staff WHERE EXISTS (SELECT 1 FROM team LIMIT 1 OFFSET 1);
SELECT name FROM staff WHERE EXISTS (SELECT 1 FROM team);
