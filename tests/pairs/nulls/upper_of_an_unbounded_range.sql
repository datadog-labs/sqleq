-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #321: sqleq-solver and sqleq-cvc5 read UPPER by its name as NULL exactly when its
--   argument is, which holds of a string and not of a range, and proved the pair
-- witness: t = {(1, '[1,)')}: the range has no upper bound, so A returns the row, and B none
create table "t" ("a" INTEGER, "r" int4range);
SELECT "a" FROM "t" WHERE upper("r") IS NULL;
SELECT "a" FROM "t" WHERE "r" IS NULL;
