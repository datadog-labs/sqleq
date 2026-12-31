-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: insert_on_conflict_do_nothing_row_that_always_collides.sql with literals: cvc5 told the
--   two lists of rows apart, and its model was called exact though both statements leave one table
-- argument: each statement's second row has the key of its first, which by then is in the table
--   (the first row put it there, or it was there already), so the second row is always dropped,
--   whatever its v, and both leave what their one first row leaves
create table "t" ("k" INTEGER NOT NULL, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES (1, 5), (1, 7) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (1, 5), (1, 8) ON CONFLICT (k) DO NOTHING;
