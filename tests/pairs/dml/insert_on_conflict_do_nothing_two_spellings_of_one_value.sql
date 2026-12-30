-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: the cost of holding an INSERT under ON CONFLICT to the spelling of what it stores:
--   nothing here reads which indexes the clause arbitrates by, so two spellings of one value
--   are not proved where the only index is over the column itself
-- argument: the unique constraint on n goes by =, which calls 2.0 and 2.00 one value, so
--   both statements drop their second row, and the first rows are one row
create table "t" ("k" INTEGER, "n" NUMERIC UNIQUE);
INSERT INTO t (k, n) VALUES (1, 2.0), (2, 2.0) ON CONFLICT DO NOTHING;
INSERT INTO t (k, n) VALUES (1, 2.0), (2, 2.00) ON CONFLICT DO NOTHING;
