-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #323: a column of a composite type was a value of a type the frontend does not
--   know, a scalar, and the pair was proved. It passed the fuzz too, which had no value for such a
--   column until #329
-- witness: t = {(1, '(1,)')}: the row has a NULL field, so it is neither NULL nor NOT NULL: A
--   returns nothing, and B 1
create type "pt" as ("x" INTEGER, "y" INTEGER);
create table "t" ("id" INTEGER PRIMARY KEY, "c" "pt");
SELECT "id" FROM "t" WHERE "c" IS NOT NULL;
SELECT "id" FROM "t" WHERE NOT ("c" IS NULL);
