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
-- origin: issue #535: RETURNING x names the whole row of a FROM relation, the UPDATE was reduced
--   as a filter on its target all the same, and sqleq-solver and cvc5 proved the pair
-- witness: t = {(1, 2, 0)}, x = {(1, 10), (2, 20)}: A returns (1,10), B returns (2,20)
create table "t" ("k" INTEGER, "k2" INTEGER, "a" INTEGER);
create table "x" ("k" INTEGER PRIMARY KEY, "v" INTEGER);
UPDATE t SET a = 1 FROM x WHERE x.k = t.k AND EXISTS (SELECT 1 FROM x x2 WHERE x2.k = t.k2) RETURNING x;
UPDATE t SET a = 1 FROM x WHERE x.k = t.k2 AND EXISTS (SELECT 1 FROM x x2 WHERE x2.k = t.k) RETURNING x;
