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
-- origin: issue #324: `nchar varying` is varchar to Postgres. The parser read a cast to nchar and
--   the alias `varying`, a word Postgres never takes for a bare column label, so the two queries
--   lowered to one plan
-- witness: t = {('abc')}: A yields abc, B yields a, the first character
create table "t" ("s" TEXT);
SELECT "s"::nchar varying FROM "t";
SELECT "s"::nchar FROM "t";
