-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #347. No operation was read of an `ALTER TABLE` on a table whose columns the reader had
--   stopped reading, so the table kept its old name, and its new one was read as the table of that
--   name in another schema, with that table's key
-- witness: r = {(1), (1)}: the renamed table has no key, so A returns 1 once and B twice
CREATE TABLE q (k INTEGER NOT NULL);
ALTER TABLE q ADD COLUMN x INTEGER;
ALTER TABLE q RENAME TO r;
CREATE TABLE s.r (k INTEGER PRIMARY KEY);
SELECT DISTINCT k FROM r;
SELECT k FROM r;
