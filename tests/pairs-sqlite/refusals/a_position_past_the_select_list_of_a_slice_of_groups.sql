-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: a position in an ORDER BY counts the select items written. The item the lowering
--   adds for an aggregate key is none of them: SQLite rejects the position 2 here, and the
--   pair is an error there
-- argument: had the position been the count beside it, the two would be one slice

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, 2 LIMIT 1;
SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, COUNT(*) LIMIT 1;
