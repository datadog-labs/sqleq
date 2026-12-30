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
-- origin: a clock function as a default takes one value per statement, the one the same call
--   written in the row takes
-- argument: A leaves at out, so Postgres stores now(), which is what B writes
create table "t" ("id" INTEGER, "at" TIMESTAMPTZ DEFAULT now());
INSERT INTO t (id) VALUES ($1);
INSERT INTO t (id, at) VALUES ($1, now());
