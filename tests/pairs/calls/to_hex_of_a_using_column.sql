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
-- origin: issue #320: the merged column of USING ("a") over an integer and a bigint is a bigint,
--   and "t"."a" the integer. The two are one column to the IR, and the pair was one plan
-- witness: t = {(-1)}, w = {(-1)}: A returns ffffffffffffffff and B ffffffff
create table "t" ("a" INTEGER);
create table "w" ("a" BIGINT);
SELECT to_hex("a") FROM "t" JOIN "w" USING ("a");
SELECT to_hex("t"."a") FROM "t" JOIN "w" USING ("a");
