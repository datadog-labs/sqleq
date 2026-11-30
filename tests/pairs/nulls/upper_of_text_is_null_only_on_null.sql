-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #321: the control. Over a string UPPER is still read as NULL exactly when its
--   argument is, and the pair is still proved
-- argument: upper of a string is a string, and NULL only for NULL
create table "t" ("a" INTEGER, "s" TEXT);
SELECT "a" FROM "t" WHERE upper("s") IS NULL;
SELECT "a" FROM "t" WHERE "s" IS NULL;
