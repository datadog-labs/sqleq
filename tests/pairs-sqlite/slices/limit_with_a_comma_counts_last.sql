-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: LIMIT m, n is not LIMIT m OFFSET n: the count is the second number
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL), (2, NULL, NULL, NULL, NULL, NULL),
--   (3, NULL, NULL, NULL, NULL, NULL), (4, NULL, NULL, NULL, NULL, NULL),
--   (5, NULL, NULL, NULL, NULL, NULL)}: A returns 3, 4 and 5, B returns 4 and 5

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff ORDER BY id LIMIT 2, 3;
SELECT id FROM staff ORDER BY id LIMIT 2 OFFSET 3;
