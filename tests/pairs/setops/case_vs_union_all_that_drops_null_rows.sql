-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: the near miss of case_vs_union_all_of_its_branches.sql: a prover that compares the two
--   sides row by row must count the row neither branch keeps
-- witness: t = {(1, NULL)}: A returns one row, NULL, and B none, since NULL <= 0 is unknown
create table "t" ("c" INTEGER, "d" INTEGER);
SELECT CASE WHEN "d" > 0 THEN "c" ELSE "d" END FROM "t";
SELECT "c" FROM "t" WHERE "d" > 0 UNION ALL SELECT "d" FROM "t" WHERE "d" <= 0;
