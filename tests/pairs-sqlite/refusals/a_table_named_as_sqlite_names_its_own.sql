-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: SQLite creates no table and no index under a name that begins with sqlite_, which it
--   keeps for its own: the pair is an error there
-- argument: NOT (x IS NULL) is x IS NOT NULL

CREATE TABLE sqlite_log (id INTEGER PRIMARY KEY, line TEXT);
SELECT id FROM sqlite_log WHERE line IS NOT NULL;
SELECT id FROM sqlite_log WHERE NOT (line IS NULL);
