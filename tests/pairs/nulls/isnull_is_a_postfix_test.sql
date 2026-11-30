-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: issue #324: the parser has NOTNULL and no ISNULL, and read the word after a select item
--   as an alias, so `q ISNULL` was `q AS isnull` and the two queries lowered to one plan
-- witness: t = {(true), (NULL)}: A yields false and true, B yields true and NULL
create table "t" ("q" BOOLEAN);
SELECT "q" ISNULL FROM "t";
SELECT "q" FROM "t";
