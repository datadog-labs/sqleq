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
-- origin: a column one INSERT writes and the other leaves out is compared, with the literal the
--   DDL declares as its default on the side that leaves it out
-- argument: A leaves a out, so Postgres stores its default, 7, which is what B writes
create table "t" ("id" INTEGER, "a" INTEGER DEFAULT 7);
INSERT INTO t (id) VALUES ($1);
INSERT INTO t (id, a) VALUES ($1, 7);
