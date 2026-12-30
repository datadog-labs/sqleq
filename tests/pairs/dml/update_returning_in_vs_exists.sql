-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: a pair of two goals, each of which takes a proof: the table the two leave and the rows
--   they return, answered one by one by a prover that reads the plan's list of them
-- argument: in a WHERE, x IN (subquery) holds exactly where some row of the subquery equals x,
--   which is what the EXISTS asks; the two statements match the same rows and assign the same value
create table "jobs" ("id" INTEGER, "org_id" INTEGER NOT NULL, "state" INTEGER NOT NULL, "attempts" INTEGER NOT NULL, unique ("id"));
create table "orgs" ("id" INTEGER, "active" BOOLEAN NOT NULL, unique ("id"));
UPDATE "jobs" SET "state" = 1 WHERE "org_id" IN (SELECT "id" FROM "orgs" WHERE "active") AND "attempts" > 2 RETURNING "id";
UPDATE "jobs" SET "state" = 1 WHERE "attempts" > 2 AND EXISTS (SELECT 1 FROM "orgs" "o" WHERE "o"."id" = "jobs"."org_id" AND "o"."active") RETURNING "id";
