-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the shared subset: a WITH query, and SUM of integers
-- argument: a WITH query read once is the derived table of the same text

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
WITH paid AS (SELECT team, SUM(pay) AS total FROM staff GROUP BY team) SELECT t.title, p.total FROM team t JOIN paid p ON p.team = t.id;
SELECT t.title, p.total FROM team t JOIN (SELECT team, SUM(pay) AS total FROM staff GROUP BY team) AS p ON p.team = t.id;
