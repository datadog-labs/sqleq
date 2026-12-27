-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: in double quotes, what is no column of the table is a string to SQLite, in CREATE INDEX
--   too: the index is over that string, and a UNIQUE one leaves the table one row at most
-- argument: no two rows of word hold the string twice, so word has no two rows

CREATE TABLE word (id INTEGER PRIMARY KEY, spelling TEXT);
CREATE UNIQUE INDEX word_spelling ON word ("speling");
SELECT a.id FROM word a JOIN word b ON a.id <> b.id;
SELECT id FROM word WHERE id IS NULL;
