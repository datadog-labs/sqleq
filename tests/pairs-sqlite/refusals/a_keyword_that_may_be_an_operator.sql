-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: after NOT, MATCH may be SQLite's operator (a NOT MATCH b) or a name: the frontend does
--   not tell the two apart there and reads no name
-- argument: NOT (a = 3) holds where a <> 3 does

CREATE TABLE schools (id INTEGER PRIMARY KEY, Virtual TEXT, name TEXT);
CREATE TABLE Match (id INTEGER PRIMARY KEY, Match INTEGER, home INTEGER REFERENCES schools (id));
SELECT id FROM Match WHERE NOT Match = 3;
SELECT id FROM Match WHERE Match <> 3;
