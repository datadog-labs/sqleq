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
-- origin: the near miss of insert_default_cell.sql: the column has a default, so DEFAULT is not
--   NULL
-- witness: t = {}, $1 = 1: A adds (1, 7), B adds (1, NULL)
create table "t" ("id" INTEGER, "a" INTEGER DEFAULT 7);
INSERT INTO t (id, a) VALUES ($1, DEFAULT);
INSERT INTO t (id, a) VALUES ($1, NULL);
