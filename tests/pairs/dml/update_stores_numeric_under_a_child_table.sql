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
-- origin: issue #534: a table that inherits from the target has a generated column of its own,
--   which the target's DDL does not show
-- witness: c = {(1, '1')}: A leaves (2.0, '2.0') in c, B leaves (2.00, '2.00')
create table "p" ("n" NUMERIC);
create table "c" ("s" TEXT GENERATED ALWAYS AS (n::text) STORED) INHERITS (p);
UPDATE p SET n = 2.0;
UPDATE p SET n = 2.00;
