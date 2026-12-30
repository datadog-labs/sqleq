-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: as character_at_the_end_of_the_smt_lib_range, without spelling the last character:
--   above U+2FFFE cvc5's alphabet has one character, so two one-character strings above it were
--   the same string and cvc5 proved the first query empty. PostgreSQL has U+2FFFF and U+30000
--   there. This is why a literal stops well short of the end, and not at the last character
-- witness: t = {(1, '𯿿', '𰀀')}, the characters U+2FFFF and U+30000: A returns the
--   row, B returns none
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT COLLATE "C", "r" TEXT COLLATE "C");
SELECT "id" FROM "t" WHERE "s" LIKE '_' AND "r" LIKE '_' AND "s" > '𯿾' AND "r" > '𯿾' AND "s" <> "r";
SELECT "id" FROM "t" WHERE false;
