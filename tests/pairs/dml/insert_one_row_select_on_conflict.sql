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
-- origin: a SELECT with no FROM yields one row at most, which comes in one order only, so it is
--   a source an INSERT with an ON CONFLICT clause is compared from, as a VALUES list is. Its
--   last item is given a name: without one the parser takes the ON for it (issue #508)
-- argument: both offer the one row (k = $1, v = $2) under the same clause
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) SELECT $1 AS k, $2 AS v ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES ($1, $2) ON CONFLICT (k) DO NOTHING;
