-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: SQLite takes a HAVING of an aggregate query alone, one with a GROUP BY or with an
--   aggregate among its select items. The aggregate in the HAVING does not make the query one:
--   the pair is an error there (#500)
-- argument: as PostgreSQL reads it, the rows are one group, and id is never NULL, so the two
--   counts are one

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT 1 FROM staff HAVING COUNT(*) > 0;
SELECT 1 FROM staff HAVING COUNT(id) > 0;
