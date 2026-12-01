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
-- origin: issue #323: ROW(a, b) was lowered as a call of a function, a scalar, and a scalar's
--   IS NOT NULL is the negation of its IS NULL. A row's is not, and sqleq-solver proved the pair
-- witness: t = {(1, NULL)}: the row is neither NULL nor NOT NULL, so A returns nothing, and B 1
create table "t" ("a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" WHERE ROW("a", "b") IS NOT NULL;
SELECT "a" FROM "t" WHERE NOT (ROW("a", "b") IS NULL);
