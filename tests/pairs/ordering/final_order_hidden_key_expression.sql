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
-- origin: issue #474: the two sides sort by an expression neither returns, written two ways.
--   Whether the two are one value is the provers' to say, of the plan that carries both
-- argument: a + b is b + a, and a > 0 is a >= 1 over the integers
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "c" INTEGER);
SELECT "a" FROM "t" WHERE "a" > 0 ORDER BY "a" + "b" DESC;
SELECT "a" FROM "t" WHERE "a" >= 1 ORDER BY "b" + "a" DESC;
