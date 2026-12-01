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
-- origin: issue #320: pg_typeof returns its argument's type, which the IR does not keep for an
--   integer, and was one function of one value under a = b
-- witness: t = {(1, 1)}: A returns integer and B bigint
create table "t" ("a" INTEGER, "b" BIGINT);
SELECT pg_typeof("a") FROM "t" WHERE "a" = "b";
SELECT pg_typeof("b") FROM "t" WHERE "a" = "b";
