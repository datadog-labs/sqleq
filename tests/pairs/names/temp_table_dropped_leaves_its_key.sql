-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-schema
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #350. `DROP TABLE p` drops the temporary table, which Postgres finds first. The reader
--   dropped the first table of the name it had, the permanent one, and read what was left, the
--   temporary table and its key, as the table
-- witness: p = {(7), (7)}: the table left has no key, so A returns 7 once and B twice
CREATE TABLE p (k INTEGER NOT NULL);
CREATE TEMP TABLE p (k INTEGER PRIMARY KEY);
DROP TABLE p;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
