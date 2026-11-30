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
-- origin: issue #322: an ORDER BY nothing takes a slice of is dropped as ordering only, before the
--   lowering reads its keys, so a set-returning call in one was never refused and the pair was
--   one plan
-- witness: t = {(1, '{7,8}')}: A returns a row for each element, two, and B one
create table "t" ("id" INTEGER PRIMARY KEY, "ta" INTEGER[]);
SELECT "id" FROM "t" ORDER BY unnest("ta");
SELECT "id" FROM "t";
