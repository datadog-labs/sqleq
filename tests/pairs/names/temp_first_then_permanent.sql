-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #350. A temporary table made from a query has no columns the reader reads, and the
--   table made after it under the same name took its place in the catalog, with its key. In the
--   session that made both, a bare `p` is the temporary one
-- witness: the temporary table is p = {(1)}, and (1) inserted again: A returns 1 once, B twice
CREATE TEMP TABLE p AS SELECT 1 AS k;
CREATE TABLE p (k INTEGER PRIMARY KEY);
SELECT DISTINCT k FROM p;
SELECT k FROM p;
