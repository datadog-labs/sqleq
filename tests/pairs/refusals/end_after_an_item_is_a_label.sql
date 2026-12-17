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
-- origin: issue #420: `end` may be a bare column label, so B is SELECT 1 AS "end" FROM "t" to
--   Postgres. The parser's statement loop stopped at the word and returned SELECT 1 with no error,
--   one plan with A, and the pair was proved
-- witness: t = {}: A returns its one row, and B none
create table "t" ("a" INTEGER);
SELECT 1;
SELECT 1 end FROM "t";
