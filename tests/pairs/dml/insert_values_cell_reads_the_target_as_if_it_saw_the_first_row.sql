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
-- origin: the near miss of insert_values_cell_reads_the_target.sql: the second key is written as if
--   its query saw the first row, which it does not
-- witness: t = {}: A adds (1, 1) and (2, 2), B adds (1, 1) and (3, 2)
create table "t" ("k" INTEGER PRIMARY KEY, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES ((SELECT COALESCE(max(k), 0) + 1 FROM t), 1), ((SELECT COALESCE(max(k), 0) + 2 FROM t), 2);
INSERT INTO t (k, v) VALUES ((SELECT COALESCE(max(k), 0) + 1 FROM t), 1), ((SELECT COALESCE(max(k), 0) + 1 FROM t) + 2, 2);
