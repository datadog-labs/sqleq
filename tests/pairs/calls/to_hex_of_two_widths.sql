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
-- origin: issue #320: an integer and a bigint are one type to the IR, so to_hex of each was one
--   function of one value under a = b, and both provers proved the pair
-- witness: t = {(-1, -1)}: A returns ffffffff, the integer's 32 bits, and B ffffffffffffffff
create table "t" ("a" INTEGER, "b" BIGINT);
SELECT to_hex("a") FROM "t" WHERE "a" = "b";
SELECT to_hex("b") FROM "t" WHERE "a" = "b";
