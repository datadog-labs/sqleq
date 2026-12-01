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
-- origin: issue #328: a call of a function the schema names "coalesce", written in quotes, was
--   lowered as the form COALESCE, which Postgres reads only where the word is not quoted
-- witness: t = {(1, 5)}: A calls the declared "coalesce", which returns its second argument, 0, so
--   A yields 1; B's COALESCE is 5 and yields nothing
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER);
create function "coalesce"(integer, integer) returns integer language sql as $$ select $2 $$;
SELECT "id" FROM "t" WHERE "coalesce"("a", 0) = 0;
SELECT "id" FROM "t" WHERE coalesce("a", 0) = 0;
