-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- origin: a column declared NUMERIC holds a number or a string, as each value reads: no one
--   kind, so its table is not read
-- argument: NOT (x IS NULL) is x IS NOT NULL

CREATE TABLE acct (id INTEGER PRIMARY KEY, due NUMERIC);
SELECT id FROM acct WHERE due IS NOT NULL;
SELECT id FROM acct WHERE NOT (due IS NULL);
