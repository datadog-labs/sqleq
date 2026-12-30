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
-- origin: two INSERTs whose lists name the same columns in two orders are compared with each
--   column of a source read as the column its list names for it; the near miss of
--   insert_lists_in_two_orders.sql, with the cells left where they were
-- witness: t = {}: A adds (1, 2), B adds (2, 1)
create table "t" ("id" INTEGER, "a" INTEGER);
INSERT INTO t (id, a) VALUES (1, 2);
INSERT INTO t (a, id) VALUES (1, 2);
