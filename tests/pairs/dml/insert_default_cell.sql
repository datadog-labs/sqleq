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
-- origin: a VALUES cell that is the keyword DEFAULT is the value the DDL gives its column
-- argument: DEFAULT in the place of a stands for 7, the default the DDL declares for a
create table "t" ("id" INTEGER, "a" INTEGER DEFAULT 7);
INSERT INTO t (id, a) VALUES ($1, DEFAULT), ($2, 3);
INSERT INTO t (id, a) VALUES ($1, 7), ($2, 3);
