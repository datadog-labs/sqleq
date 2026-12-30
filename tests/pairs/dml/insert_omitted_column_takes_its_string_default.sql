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
-- origin: a string default is written in the row for a column the statement leaves out where the
--   column's type reads nothing but the string, as a string type does
-- argument: A leaves a out, so Postgres stores its default, 'now', the three letters, which is
--   what B writes
create table "t" ("id" INTEGER, "a" TEXT DEFAULT 'now');
INSERT INTO t (id) VALUES ($1);
INSERT INTO t (id, a) VALUES ($1, 'now');
