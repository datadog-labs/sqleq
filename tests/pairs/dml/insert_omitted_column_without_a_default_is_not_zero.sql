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
-- origin: the near miss of insert_omitted_column_without_a_default_is_null.sql: NULL is not 0
-- witness: t = {}, u = {(1, 1)}, $1 = 0: A adds (1, NULL), B adds (1, 0)
create table "t" ("id" INTEGER, "a" INTEGER);
create table "u" ("x" INTEGER, "y" INTEGER);
INSERT INTO t (id) SELECT x FROM u WHERE y > $1;
INSERT INTO t (id, a) SELECT x, 0 FROM u WHERE y > $1;
