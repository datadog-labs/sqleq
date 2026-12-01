-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: issue #323: the control. ROW(a, b) is the row (a, b) is, and its = is the comparison of
--   its fields, which is what the frontend reads of a row
-- argument: a row = is true where every pair of fields is equal, false where some pair differs
--   and NULL otherwise, which is the conjunction of the two comparisons
create table "t" ("a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" WHERE ROW("a", "b") = ROW(1, 2);
SELECT "a" FROM "t" WHERE "a" = 1 AND "b" = 2;
