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
-- origin: an ON CONFLICT DO UPDATE clause is compared by the names it reads: a column under
--   Postgres's folding, and the target under the name each statement gives it
-- argument: the two clauses assign v the same sum of the row offered and the row kept, and the
--   two statements offer the same row
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES ($1, $2) ON CONFLICT (k) DO UPDATE SET v = excluded.v + t.v;
INSERT INTO t AS x (v, k) VALUES ($2, $1) ON CONFLICT ("k") DO UPDATE SET "v" = EXCLUDED."v" + x.v;
