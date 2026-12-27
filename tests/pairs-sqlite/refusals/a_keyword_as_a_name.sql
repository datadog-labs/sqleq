-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a word SQLite gives a meaning of its own is read as a name only in quotes: where the
--   parser took it for a name, SQLite may have taken it for the keyword
-- argument: = holds the same of its two operands in either order

CREATE TABLE opt (key TEXT, value TEXT);
SELECT value FROM opt WHERE key = 'a';
SELECT value FROM opt WHERE 'a' = key;
