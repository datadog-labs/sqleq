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
-- origin: issue #474: both sides sort by id, which neither returns, and then by two different
--   columns. id is the table's key, so what follows it orders nothing: the plan carries id
--   alone, and a proof of it is a proof of the list
-- argument: no two rows of t have one id, so both sides return t.a in the order of id
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "c" INTEGER);
SELECT "a" FROM "t" ORDER BY "id", "b";
SELECT "a" FROM "t" WHERE true ORDER BY "id", "c";
