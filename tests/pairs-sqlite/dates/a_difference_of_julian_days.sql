-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- origin: JULIANDAY is a float, and a difference of two is float arithmetic, a function to the
--   provers; the two conditions of the filter are written in the other order
-- argument: AND in either order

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
SELECT id FROM staff WHERE JULIANDAY(seen) - JULIANDAY(joined) > 30 AND pay > 10;
SELECT id FROM staff WHERE pay > 10 AND JULIANDAY(seen) - JULIANDAY(joined) > 30;
