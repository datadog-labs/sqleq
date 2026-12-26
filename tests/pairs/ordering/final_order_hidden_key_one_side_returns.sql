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
-- origin: issue #474: one side sorts by a column it returns and the other by an expression it
--   does not. The plan reads the column again on the one side and carries the expression on the
--   other, so a proof says the two keys are one value on every row
-- argument: b + 0 is b where b is not NULL, and NULL where it is
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "c" INTEGER);
SELECT "a", "b" FROM "t" ORDER BY "b";
SELECT "a", "b" FROM "t" WHERE true ORDER BY "b" + 0;
