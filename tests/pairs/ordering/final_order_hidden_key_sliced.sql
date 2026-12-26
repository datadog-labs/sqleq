-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: issue #474: a slice by a key neither side returns. The plan sorts by the key and keeps
--   it as a column, so a proof says the two slices hold the same rows with the same keys
-- argument: over the integers a > 0 is a >= 1, and both sides take the first three rows by b
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "c" INTEGER);
SELECT "a" FROM "t" WHERE "a" > 0 ORDER BY "b" LIMIT 3;
SELECT "a" FROM "t" WHERE "a" >= 1 ORDER BY "b" LIMIT 3;
