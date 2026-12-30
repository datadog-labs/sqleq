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
-- origin: an INSERT without a column list writes the first columns of its table in the order the
--   DDL declares them, and is compared so with one that has a list
-- witness: t = {}: A adds (1, 2), B adds (2, 1)
create table "t" ("id" INTEGER, "a" INTEGER);
INSERT INTO t VALUES (1, 2);
INSERT INTO t (a, id) VALUES (1, 2);
