-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- origin: SQLite has SUBSTR under the name SUBSTRING as well. From a start and for a length
--   written out, neither negative, it takes the characters PostgreSQL's SUBSTRING does, and is in
--   the plan as that
-- argument: two names of one function

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT SUBSTR(joined, 1, 4), COUNT(*) FROM staff GROUP BY SUBSTR(joined, 1, 4);
SELECT SUBSTRING(joined, 1, 4), COUNT(*) FROM staff GROUP BY SUBSTRING(joined, 1, 4);
