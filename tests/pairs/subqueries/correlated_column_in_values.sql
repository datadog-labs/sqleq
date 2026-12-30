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
-- origin: a column of an enclosing row in a VALUES list was refused as one the frontend could
--   not resolve, and pinned as that refusal (#68). The list is lowered where it stands since
--   #546, so the pair is lowered, and no prover may prove it
-- witness: t = {(1, 1, 2)}: A tests 1 IN (2, 1) and returns 1, B tests 1 = 2 and returns no rows
create table "t" ("id" INTEGER, "a" INTEGER, "b" INTEGER);
SELECT id FROM t WHERE a IN (VALUES (t.b), (1));
SELECT id FROM t WHERE a = b;
