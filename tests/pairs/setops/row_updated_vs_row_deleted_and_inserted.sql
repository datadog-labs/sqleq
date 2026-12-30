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
-- catalog: inferred-seeded
-- origin: the near miss of update_as_case_vs_rows_written_and_rows_left.sql: the rows written are
--   replaced by one row that reads no table, which a prover that compares the two sides row by
--   row of "t" must not take for them
-- witness: t = {}, $1 = 1: A returns no row and B one, (1, 5); with two rows of id 1, A returns
--   two rows and B one
create table "t" ("id" INTEGER, "c" INTEGER);
SELECT "id", 5 FROM "t" WHERE "id" = $1 UNION ALL SELECT "id", "c" FROM "t" WHERE ("id" = $1) IS NOT TRUE;
SELECT $1::INTEGER, 5 UNION ALL SELECT "id", "c" FROM "t" WHERE ("id" = $1) IS NOT TRUE;
