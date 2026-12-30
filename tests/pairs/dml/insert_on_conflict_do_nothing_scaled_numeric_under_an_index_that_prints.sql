-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: the control of insert_on_conflict_do_nothing_under_an_index_that_prints.sql: a
--   numeric(10,2) column holds one spelling of each value, so whatever reads the stored row
--   reads a function of what = compares
-- argument: Postgres rounds 2.0 and 2.00 to 2.00 as it stores them, so the index over
--   n::text sees one key in both statements' second rows, and both drop it
create table "t" ("k" INTEGER, "n" NUMERIC(10,2));
create unique index "t_n" on "t" ((n::text));
INSERT INTO t (k, n) VALUES (1, 2.0), (2, 2.0) ON CONFLICT DO NOTHING;
INSERT INTO t (k, n) VALUES (1, 2.0), (2, 2.00) ON CONFLICT DO NOTHING;
