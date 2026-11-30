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
-- origin: issue #331: sqleq-fuzz read each value of a bit(n) result back through a cast to `bit`,
--   which is bit(1), and compared the two columns by their first bit
-- witness: t = {(1, 2)}: A returns 0010 and B 0101, the first bit kept and the other three flipped
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER NOT NULL);
SELECT "a"::bit(4) FROM "t";
SELECT ~("a"::bit(4)) # B'1000' FROM "t";
