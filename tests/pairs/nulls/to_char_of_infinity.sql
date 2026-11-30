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
-- origin: issue #321: sqleq-solver and sqleq-cvc5 read TO_CHAR by its name as NULL exactly when an
--   argument is, which holds of a number and not of a timestamp, and proved the pair
-- witness: t = {(1, 'infinity')}: to_char of an infinite timestamp is NULL, so A returns the row,
--   and B none
create table "t" ("a" INTEGER, "ts" TIMESTAMP);
SELECT "a" FROM "t" WHERE to_char("ts", 'YYYY') IS NULL;
SELECT "a" FROM "t" WHERE "ts" IS NULL;
