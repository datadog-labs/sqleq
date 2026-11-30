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
-- origin: issue #328: a call of a function the schema names trim_both was lowered under the name
--   the frontend gives TRIM(BOTH .. FROM ..), which sqleq-cvc5 reads as NULL exactly when an
--   argument is, and proved the pair
-- witness: t = {(1, 'a')}: A calls the declared trim_both, which returns NULL, so A yields 1; B
--   yields nothing
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT NOT NULL);
create function trim_both(text, text) returns text language sql as $$ select null::text $$;
SELECT "id" FROM "t" WHERE trim_both("s", 'x') IS NULL;
SELECT "id" FROM "t" WHERE "s" IS NULL;
