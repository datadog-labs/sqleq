-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the shared subset: GROUP BY, HAVING and a derived table with an alias
-- argument: HAVING keeps the groups a filter over the grouped rows keeps

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT team, COUNT(*) FROM staff GROUP BY team HAVING COUNT(*) > 1;
SELECT g.team, g.n FROM (SELECT team, COUNT(*) AS n FROM staff GROUP BY team) AS g WHERE g.n > 1;
