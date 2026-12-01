-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #350. A table made as `pg_temp.p` is a temporary table, which a bare `p` reads in the
--   session that made it. It was read as a table of a schema named pg_temp, and the bare name as
--   the permanent table, with its key
-- witness: in that session p is the temporary table, p = {(7), (7)}: A returns 7 once, B twice
CREATE TABLE p (k INTEGER PRIMARY KEY);
CREATE TABLE pg_temp.p (k INTEGER);
SELECT DISTINCT k FROM p;
SELECT k FROM p;
