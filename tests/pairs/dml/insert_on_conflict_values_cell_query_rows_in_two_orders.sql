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
-- origin: two rows of one key, one of them holding a query, offered in two orders under DO NOTHING:
--   the first row offered is the one kept
-- witness: t = {}, u = {(9, 9)}: A keeps (1, 9), B keeps (1, 5)
create table "t" ("k" INTEGER PRIMARY KEY, "v" INTEGER);
create table "u" ("a" INTEGER, "b" INTEGER);
INSERT INTO t (k, v) VALUES (1, (SELECT max(a) FROM u)), (1, 5) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (1, 5), (1, (SELECT max(a) FROM u)) ON CONFLICT (k) DO NOTHING;
