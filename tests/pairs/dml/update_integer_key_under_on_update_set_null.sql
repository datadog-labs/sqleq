-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #536, the control: an integer has one spelling, so storing 2 over 2 changes no
--   byte of the key and runs no action; the guard stays free
-- argument: A and B differ on the rows with v = 5 and n = 2, which A writes with the key they
--   hold; Postgres takes that key as unchanged, and c is left alone
create table "p" ("n" INTEGER PRIMARY KEY, "v" INTEGER);
create table "c" ("id" INTEGER, "n" INTEGER REFERENCES p (n) ON UPDATE SET NULL);
UPDATE p SET n = 2 WHERE v = 5;
UPDATE p SET n = 2 WHERE v = 5 AND n IS DISTINCT FROM 2;
