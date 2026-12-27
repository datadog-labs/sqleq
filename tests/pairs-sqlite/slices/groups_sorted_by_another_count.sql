-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: the aggregate a slice of groups is sorted by is the one written, COUNT(*) or
--   COUNT(pay), though the select list holds neither
-- witness: staff = {(1, NULL, 1, NULL, NULL, NULL), (2, NULL, 1, NULL, NULL, NULL),
--   (3, NULL, 2, 5, NULL, NULL)}: A returns 1, the team of two rows, B returns 2, the team of
--   one pay

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, team LIMIT 1;
SELECT team FROM staff GROUP BY team ORDER BY COUNT(pay) DESC, team LIMIT 1;
