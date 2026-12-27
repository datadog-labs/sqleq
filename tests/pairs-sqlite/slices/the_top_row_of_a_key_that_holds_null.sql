-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: a PRIMARY KEY that is not the row id holds NULL in SQLite, so the first row of its
--   ascending order is no MIN; to PostgreSQL a key holds none, and the two are one plan
-- witness: word = {(NULL, 1), ('a', 2)}: A returns (1, NULL) and (2, NULL), B returns (1, 'a')
--   and (2, 'a')

CREATE TABLE word (spelling TEXT PRIMARY KEY, n INTEGER);
SELECT n, (SELECT spelling FROM word ORDER BY spelling LIMIT 1) FROM word;
SELECT n, (SELECT MIN(spelling) FROM word) FROM word;
