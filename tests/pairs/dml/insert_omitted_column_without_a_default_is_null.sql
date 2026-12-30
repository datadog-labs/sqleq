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
-- origin: a column with no default that one INSERT leaves out and the other writes holds NULL on
--   the side that leaves it out
-- argument: A leaves a out, which has no default, so Postgres stores NULL, which is what B writes
create table "t" ("id" INTEGER, "a" INTEGER);
create table "u" ("x" INTEGER, "y" INTEGER);
INSERT INTO t (id) SELECT x FROM u WHERE y > $1;
INSERT INTO t (id, a) SELECT x, NULL FROM u WHERE y > $1;
