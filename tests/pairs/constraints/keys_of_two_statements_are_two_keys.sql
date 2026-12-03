-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: #345, the control. Postgres folds the key declarations of one `CREATE TABLE`, not a key
--   that a later `ALTER TABLE` adds over the same columns: that is an index of its own
-- argument: the primary key stands after the drop of `u`, so k is unique and DISTINCT removes nothing
CREATE TABLE p (k INTEGER NOT NULL, PRIMARY KEY (k));
ALTER TABLE p ADD CONSTRAINT u UNIQUE (k);
ALTER TABLE p DROP CONSTRAINT u;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
