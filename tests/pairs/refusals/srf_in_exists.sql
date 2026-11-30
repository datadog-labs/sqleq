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
-- origin: issue #322: the same in an EXISTS. regexp_matches was a scalar, so the subquery was one
--   that always returns a row, and the pair was proved
-- witness: t = {(1, 'x')}: nothing in 'x' matches, so the subquery has no row and A returns
--   nothing, and B the row
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT);
SELECT "id" FROM "t" WHERE EXISTS (SELECT regexp_matches("s", 'a'));
SELECT "id" FROM "t";
