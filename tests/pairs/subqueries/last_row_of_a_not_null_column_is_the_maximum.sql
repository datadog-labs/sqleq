-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415, shape 3, with the order PostgreSQL takes for DESC when nothing is said, which
--   is NULLS FIRST. The column is declared NOT NULL, so there is no NULL to sort first
-- argument: every row sorted has a made_at, so the first row descending holds the greatest, which
--   is max; with no row the subquery is NULL, as max is
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "made_at" TIMESTAMPTZ NOT NULL);
SELECT max("made_at") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "made_at" FROM "jobs" WHERE "queue" = $1 ORDER BY "made_at" DESC LIMIT 1);
