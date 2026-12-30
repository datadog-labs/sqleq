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
-- origin: a column of DEFAULT cells over a sequence is a column left out, so the rows are compared
--   in their order (docs/SOUNDNESS.md); the near miss of
--   insert_default_cells_of_a_sequence_column.sql
-- witness: t = {}, the sequence fresh: A adds (1, 1) and (2, 2), B adds (1, 2) and (2, 1)
create table "t" ("id" SERIAL, "a" INTEGER);
INSERT INTO t (id, a) VALUES (DEFAULT, 1), (DEFAULT, 2);
INSERT INTO t (id, a) VALUES (DEFAULT, 2), (DEFAULT, 1);
