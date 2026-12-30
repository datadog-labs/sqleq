-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: under ON CONFLICT DO NOTHING the first of two rows of one statement that collide is the
--   one kept, so two INSERTs of one bag of rows in two orders leave two tables; the near miss of
--   insert_on_conflict_do_nothing.sql
-- witness: t = {}: A leaves (1, 2), B leaves (1, 3)
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES (1, 2), (1, 3) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (1, 3), (1, 2) ON CONFLICT (k) DO NOTHING;
