-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #536: the guard is not free on a key a foreign key acts on: A stores 3.00 over
--   a row that held 3.0, which runs the action, and B leaves the row
-- witness: p = {(3.0)}, c = {(1, 3.0)}: A leaves (1, NULL) in c, B leaves c as it is
create table "p" ("n" NUMERIC PRIMARY KEY);
create table "c" ("id" INTEGER, "n" NUMERIC REFERENCES p (n) ON UPDATE SET NULL);
UPDATE p SET n = 3.00 WHERE n = 3;
UPDATE p SET n = 3.00 WHERE n = 3 AND n IS DISTINCT FROM 3.00;
