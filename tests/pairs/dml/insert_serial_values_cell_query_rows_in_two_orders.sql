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
-- origin: the near miss of insert_serial_values_cell_query_two_spellings.sql: the rows change places,
--   so each takes the other's draw
-- witness: t = {}, u = {(5, 7)}, the sequence at its start: A adds (1, 1, 5) and (2, 2, 5),
--   B adds (1, 2, 5) and (2, 1, 5)
create table "t" ("id" SERIAL, "k" INTEGER, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES (1, (SELECT max(a) FROM u)), (2, 5);
INSERT INTO t (k, v) VALUES (2, 5), (1, (SELECT max(a) FROM u));
