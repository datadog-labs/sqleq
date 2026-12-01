-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #323: count of a column counts the rows where it is not NULL, which for a scalar
--   are the rows IS NOT NULL keeps. A row with a NULL field is counted and is not IS NOT NULL
-- witness: t = {(1, '(1,)')}: A counts the row, 1, and B keeps none, 0
create type "pt" as ("x" INTEGER, "y" INTEGER);
create table "t" ("id" INTEGER PRIMARY KEY, "c" "pt");
SELECT count("c") FROM "t";
SELECT count(*) FROM "t" WHERE "c" IS NOT NULL;
