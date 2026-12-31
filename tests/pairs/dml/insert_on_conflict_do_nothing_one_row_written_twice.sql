-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: cvc5's model of one row against two was called exact though both statements
--   leave one table (#560)
-- argument: the second row has the key of the first, which by then is in the table, so it is
--   always dropped, and both statements leave what the first row leaves
create table "t" ("k" INTEGER NOT NULL, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES (1, 5) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (1, 5), (1, 5) ON CONFLICT (k) DO NOTHING;
