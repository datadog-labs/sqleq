-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: issue #324: outside a select list the parser failed on ISNULL, and the pair was refused
--   as Postgres syntax the frontend does not read
-- argument: ISNULL is Postgres's postfix spelling of IS NULL, at the same precedence
create table "t" ("a" INTEGER, "p" BOOLEAN, "q" BOOLEAN);
SELECT "a" FROM "t" WHERE "p" AND "q" ISNULL;
SELECT "a" FROM "t" WHERE "p" AND "q" IS NULL;
