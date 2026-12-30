-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two INSERTs with one ON CONFLICT clause are compared by their rows in order, which is
--   more than the pair asks: the statements may leave one table from two lists of rows, and such
--   a pair is not proved
-- argument: each statement's second row has the key of its first, which by then is in the table
--   (the first row put it there, or it was there already), so the second row is always dropped,
--   whatever its v, and both leave what their first rows leave
create table "t" ("k" INTEGER NOT NULL, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES (1, $1), (1, $2) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (1, $1), (1, COALESCE($2, 0)) ON CONFLICT (k) DO NOTHING;
