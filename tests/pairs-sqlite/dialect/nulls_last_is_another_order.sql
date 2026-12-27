-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent-unordered
-- expect frontend: emit-reflexive-unordered
-- expect fuzz: counterexample-order
-- expect sqleq-solver: proved-literal-unordered
-- origin: to PostgreSQL the two are one order, to SQLite two
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL), (2, NULL, NULL, 5, NULL, NULL)}: A
--   returns row 1 and then row 2, B row 2 and then row 1
-- argument: the two differ in their ORDER BY alone, which changes no row

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, pay FROM staff ORDER BY pay;
SELECT id, pay FROM staff ORDER BY pay NULLS LAST;
