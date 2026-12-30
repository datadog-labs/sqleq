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
-- origin: the near miss of insert_omitted_column_takes_its_default.sql: the side that writes the
--   column writes another value than its default
-- witness: t = {}, $1 = 1: A adds (1, 7), B adds (1, 8)
create table "t" ("id" INTEGER, "a" INTEGER DEFAULT 7);
INSERT INTO t (id) VALUES ($1);
INSERT INTO t (id, a) VALUES ($1, 8);
