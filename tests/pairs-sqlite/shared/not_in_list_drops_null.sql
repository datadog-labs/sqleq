-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: the shared subset: NOT IN is never true of a NULL
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL)}: pay NOT IN (1, 2) is NULL, so A returns
--   nothing, and B returns the row

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE pay NOT IN (1, 2);
SELECT id FROM staff WHERE pay IS NULL OR (pay <> 1 AND pay <> 2);
