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
-- origin: a correlated column it does not resolve (here, in a LIMIT count) is refused, not
--   lowered (docs/SOUNDNESS.md); a pin for each documented refusal (#68). A count is lowered in
--   an empty scope, and one that names a column is refused under an enclosing query (#547)
-- witness: t = {(1, 5, 0)}: A takes no row of the subquery and returns no rows, B takes one and
--   returns 1
create table "t" ("id" INTEGER, "a" INTEGER, "b" INTEGER);
SELECT id FROM t WHERE a IN (SELECT t2.a FROM t t2 ORDER BY t2.a LIMIT t.b);
SELECT id FROM t WHERE a IN (SELECT t2.a FROM t t2 ORDER BY t2.a LIMIT t.id);
