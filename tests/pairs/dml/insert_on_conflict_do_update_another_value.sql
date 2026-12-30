-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: under one ON CONFLICT clause the two statements' rows are compared as values; the near
--   miss of insert_on_conflict_do_update_cells_that_agree.sql, with another value for a NULL
-- witness: t = {}, $1 = 1, $2 = NULL: A adds (1, 0), B adds (1, 1)
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES ($1, COALESCE($2, 0)) ON CONFLICT (k) DO UPDATE SET v = excluded.v;
INSERT INTO t (k, v) VALUES ($1, CASE WHEN $2 IS NULL THEN 1 ELSE $2 END) ON CONFLICT (k) DO UPDATE SET v = excluded.v;
