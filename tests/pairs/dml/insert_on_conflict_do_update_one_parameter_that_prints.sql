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
-- catalog: inferred-seeded
-- origin: under ON CONFLICT a stored value is held to its spelling, and one parameter is one
--   spelling: the pair is still proved where the clause prints the row
-- argument: both offer the row (k = $1, n = $2), the same numeric spelled the same way, so
--   excluded.n::text is one string
create table "t" ("k" INTEGER PRIMARY KEY, "n" NUMERIC, "s" TEXT);
INSERT INTO t (k, n) VALUES ($1 + 0, $2::numeric) ON CONFLICT (k) DO UPDATE SET s = excluded.n::text;
INSERT INTO t (n, k) VALUES ($2::numeric, $1) ON CONFLICT (k) DO UPDATE SET s = excluded.n::text;
