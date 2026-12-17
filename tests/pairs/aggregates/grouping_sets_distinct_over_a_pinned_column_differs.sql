-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: not-comparable
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: issue #433: what the rule costs. A level with grouping sets, a DISTINCT and a WHERE is
--   one PostgreSQL 17 may compute wrongly, so the fuzz gives the pair no verdict, and this
--   difference, which 17.11 and 18.7 both show, is left to the provers not to prove
-- witness: t = {}: A returns the total's row, (NULL), and B nothing
create table "t" ("a" INTEGER);
SELECT DISTINCT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a");
SELECT DISTINCT "a" FROM "t" WHERE "a" = 7 GROUP BY "a";
