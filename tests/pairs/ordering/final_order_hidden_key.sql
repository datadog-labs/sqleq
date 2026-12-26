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
-- origin: issue #474: both sides sort by b, which neither returns. The plan carries b as a
--   column after a on each side, so a proof of it says the two results hold the same rows with
--   the same sort keys: the same list
-- argument: WHERE true keeps every row, and both sides sort by t.b
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY "b";
SELECT "a" FROM "t" WHERE true ORDER BY "b";
