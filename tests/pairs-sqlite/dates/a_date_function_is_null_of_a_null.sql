-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- origin: a date function is NULL of a NULL argument, which the provers are not told, since it is
--   NULL of other strings as well: a true pair that stays unproved
-- argument: STRFTIME('%Y', NULL) is NULL, and NULL = '2014' is not true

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
SELECT id FROM staff WHERE STRFTIME('%Y', joined) = '2014' AND joined IS NOT NULL;
SELECT id FROM staff WHERE STRFTIME('%Y', joined) = '2014';
