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
-- origin: a table against a split of it whose two halves share rows: a prover that compares the
--   two sides row by row must count the row both halves keep twice
-- witness: t = {(7, 1)}: A returns one row and B two, since 1 > 0 and 1 <= 1
create table "t" ("c" INTEGER, "d" INTEGER);
SELECT "c" FROM "t";
SELECT "c" FROM "t" WHERE "d" > 0 UNION ALL SELECT "c" FROM "t" WHERE "d" <= 1 OR "d" IS NULL;
