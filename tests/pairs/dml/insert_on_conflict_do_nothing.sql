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
-- origin: two INSERTs with one ON CONFLICT clause do the same with each row, so they are
--   compared by their rows in order; the clause is one where it names the same columns, however
--   it spells them
-- argument: both give Postgres the row (k = $1, v = $2) and then (k = $3, v = $4), and each row
--   is kept or dropped by the same rule against the same rows
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES ($1, $2), ($3, $4) ON CONFLICT ("k") DO NOTHING;
INSERT INTO t (v, k) VALUES ($2, $1), ($4, $3) on conflict (K) do nothing;
