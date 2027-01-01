-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: CEIL, one of SQLite's mathematical functions (#600), which the dialect does not read:
--   of an integer it is that integer, where PostgreSQL's is a float, so its quotient by an
--   integer is the integers' to SQLite and the floats' to PostgreSQL
-- witness: staff = {(1, NULL, NULL, 3, NULL, NULL)}: A returns (1, 1) and B (1, 1.5)

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, CEIL(pay) / 2 FROM staff;
SELECT id, CAST(pay AS DOUBLE PRECISION) / 2 FROM staff;
