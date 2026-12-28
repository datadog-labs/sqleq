-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- origin: CURRENT_TIMESTAMP, CURRENT_DATE and CURRENT_TIME read the clock
-- argument: at one moment CURRENT_TIMESTAMP is DATETIME('now')

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  seen DATETIME
);
SELECT id, CURRENT_TIMESTAMP FROM staff;
SELECT id, DATETIME('now') FROM staff;
