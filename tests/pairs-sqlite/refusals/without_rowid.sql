-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a WITHOUT ROWID table holds its PRIMARY KEY to NOT NULL, another rule than the one
--   read
-- argument: NOT (x IS NULL) is x IS NOT NULL

CREATE TABLE w (id INTEGER PRIMARY KEY, n INTEGER) WITHOUT ROWID;
SELECT id FROM w WHERE n IS NOT NULL;
SELECT id FROM w WHERE NOT (n IS NULL);
