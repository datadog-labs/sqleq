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
-- origin: issue #325: the parser ranks `~` with the comparisons and Postgres with `||`, so the bare
--   `s ~ r || 'a'` was grouped as B and the two queries lowered to one plan
-- witness: t = {(1, 'ba', 'b')}: A is `(s ~ r) || 'a'` and yields the text truea, B yields the
--   boolean true
create table "t" ("id" INTEGER, "s" TEXT, "r" TEXT);
SELECT "s" ~ "r" || 'a' FROM "t";
SELECT "s" ~ ("r" || 'a') FROM "t";
