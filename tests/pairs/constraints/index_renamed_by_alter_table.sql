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
-- origin: #348. Postgres takes `ALTER TABLE` on an index's name and renames the index. The name was
--   looked up among the tables only, so the key kept its old name and outlived the `DROP INDEX`
-- witness: p = {(7), (7)}: the table has no key, so A returns 7 once and B twice
CREATE TABLE p (k INTEGER NOT NULL);
CREATE UNIQUE INDEX ux ON p (k);
ALTER TABLE ux RENAME TO uy;
DROP INDEX uy;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
