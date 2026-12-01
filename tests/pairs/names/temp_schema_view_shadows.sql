-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: error
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #350. A view made as `pg_temp.p` is a temporary view, which a bare `p` reads in the
--   session that made it. The bare name was read as the table, with its key
-- witness: in that session p is the view, which yields 1 twice: A returns 1 once, B twice
CREATE TABLE p (k INTEGER PRIMARY KEY);
CREATE VIEW pg_temp.p AS SELECT 1 AS k UNION ALL SELECT 1;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
