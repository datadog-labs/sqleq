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
-- catalog: inferred-seeded
-- origin: the control of issue #536's fix: an integer key has one spelling, so what the foreign
--   key copies is one value
-- argument: the two WHEREs are one predicate and both store $1, which c receives as it is
create table "p" ("n" INTEGER PRIMARY KEY);
create table "c" ("n" INTEGER REFERENCES p (n) ON UPDATE CASCADE, "s" TEXT GENERATED ALWAYS AS (n::text) STORED);
UPDATE p SET n = $1 WHERE n = $2;
UPDATE p SET n = $1 WHERE $2 = n;
