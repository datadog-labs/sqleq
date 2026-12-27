-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: the shared subset: CASE, whose ELSE takes a row its condition is NULL on
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL)}: A returns 'low', B returns 'high'

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT CASE WHEN pay > 10 THEN 'high' ELSE 'low' END FROM staff;
SELECT CASE WHEN pay <= 10 THEN 'low' ELSE 'high' END FROM staff;
