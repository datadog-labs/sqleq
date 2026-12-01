-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #328, by the cause of #321: "substring" in quotes is a call, and with a pattern
--   it is Postgres's regular-expression form. sqleq-solver read SUBSTRING by its name as NULL
--   exactly when an argument is, which holds of the positional form only, and proved the pair
-- witness: t = {(1, 'a')}: nothing in 'a' matches 'x', so the substring is NULL and A returns the
--   row, and B none
create table "t" ("a" INTEGER, "s" TEXT);
SELECT "a" FROM "t" WHERE "substring"("s", 'x') IS NULL;
SELECT "a" FROM "t" WHERE "s" IS NULL;
