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
-- origin: two INSERTs that leave out a column whose default is nextval() add the same bag of
--   rows in two orders, and are compared row for row (docs/SOUNDNESS.md); the near miss of
--   insert_omits_a_sequence_column.sql. Before the rows were compared in order the pair was
--   refused (#68)
-- witness: t = {}, the sequence fresh: A adds (1, 1) and (2, 2), B adds (1, 2) and (2, 1)
create table "t" ("id" SERIAL, "a" INTEGER);
INSERT INTO t (a) VALUES (1), (2);
INSERT INTO t (a) VALUES (2), (1);
