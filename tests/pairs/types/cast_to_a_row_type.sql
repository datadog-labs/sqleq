-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #323: a cast to a composite type of the DDL's was a cast to a type the frontend
--   does not know, whose values are scalars
-- witness: t = {(1, '(1,)')}: the text is a row with a NULL field, neither NULL nor NOT NULL: A
--   returns nothing, and B 1
create type "pt" as ("x" INTEGER, "y" INTEGER);
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT);
SELECT "id" FROM "t" WHERE "s"::"pt" IS NOT NULL;
SELECT "id" FROM "t" WHERE NOT ("s"::"pt" IS NULL);
