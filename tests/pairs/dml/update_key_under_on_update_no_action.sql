-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #536, the control: NO ACTION writes nothing in c whatever the key's spelling,
--   and what the key does ON DELETE is nothing an UPDATE runs
-- argument: p's rows are equal by =, and c is not written; where a row of c refers to the old
--   key, both statements fail
create table "p" ("n" NUMERIC PRIMARY KEY);
create table "c" ("id" INTEGER, "n" NUMERIC REFERENCES p (n) ON UPDATE NO ACTION ON DELETE SET NULL);
UPDATE p SET n = 3.0 WHERE n = 1;
UPDATE p SET n = 3.00 WHERE n = 1;
