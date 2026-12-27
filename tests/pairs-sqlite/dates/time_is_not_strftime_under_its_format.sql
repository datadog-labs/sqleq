-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- origin: TIME and DATETIME of a time value alone are functions of their own in the plan, not
--   STRFTIME under the formats they write: of the time value `subsec`, the present moment with
--   its fraction, they write the fraction of the second and the formats do not
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL, 'subsec')}: at one moment A returns
--   (1, '13:05:36.574') and B (1, '13:05:36'). The row reads the clock, so the engine compares
--   no such row and finds nothing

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
SELECT id, TIME(seen) FROM staff;
SELECT id, STRFTIME('%H:%M:%S', seen) FROM staff;
