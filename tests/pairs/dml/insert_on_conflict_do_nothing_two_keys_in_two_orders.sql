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
-- origin: cvc5's model of the two lists of rows was called exact though both statements
--   leave one table (#560)
-- argument: the two rows have different keys, so neither meets the other, and each is stored
--   or dropped by what the table held before the statement, whichever of the two comes first
create table "t" ("k" INTEGER NOT NULL, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES (1, 5), (2, 6) ON CONFLICT (k) DO NOTHING;
INSERT INTO t (k, v) VALUES (2, 6), (1, 5) ON CONFLICT (k) DO NOTHING;
