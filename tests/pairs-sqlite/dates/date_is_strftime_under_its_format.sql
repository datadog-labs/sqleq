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
-- origin: DATE of a time value alone is STRFTIME of it under the format DATE writes: one plan
-- argument: SQLite computes DATE by the routine that computes STRFTIME, with the format fixed,
--   and a date has no fraction of a second to write; `tests/fuzz/sqlite_engine.rs` asks it over
--   generated strings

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
SELECT id, DATE(seen), DATE(joined) FROM staff;
SELECT id, STRFTIME('%Y-%m-%d', seen), STRFTIME('%Y-%m-%d', joined) FROM staff;
