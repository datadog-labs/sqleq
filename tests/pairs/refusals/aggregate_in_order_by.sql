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
-- origin: issue #322: an aggregate in an ORDER BY makes a query with no other an aggregate query,
--   one row. The ORDER BY was dropped as ordering only, and the pair was one plan
-- witness: t = {(1), (2)}: A returns one row, and B two
create table "t" ("id" INTEGER PRIMARY KEY);
SELECT 1 FROM "t" ORDER BY count(*);
SELECT 1 FROM "t";
