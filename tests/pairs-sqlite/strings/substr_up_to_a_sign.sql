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
-- origin: the idiom that cuts a string at a sign: the length is computed, INSTR less one, which is
--   -1 where the sign is absent. The position is no number written out, so SUBSTR is under
--   SQLite's own name, over SQLite's own subtraction
-- argument: the same text but for the case of the names

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, SUBSTR(name, 1, INSTR(name, ':') - 1) FROM staff;
select ID, substr(NAME, 1, instr(NAME, ':') - 1) from STAFF;
