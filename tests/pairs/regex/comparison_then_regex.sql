-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #325: the same precedence from the other side. Postgres reads `p = s ~ r` as B,
--   and the parser as `(p = s) ~ r`, which is another predicate, so the bare spelling is refused
-- argument: `~` binds tighter than `=` in Postgres, so A is B written without its parentheses
create table "t" ("id" INTEGER, "p" BOOLEAN, "s" TEXT, "r" TEXT);
SELECT "id" FROM "t" WHERE "p" = "s" ~ "r";
SELECT "id" FROM "t" WHERE "p" = ("s" ~ "r");
