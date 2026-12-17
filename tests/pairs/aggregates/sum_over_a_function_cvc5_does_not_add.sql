-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: issue #418: SUM over a value cvc5 has no addition for. abs(n) reaches the cvc5 encoding
--   as an uninterpreted function into a sort of its own, and the sum of such values was handed
--   to cvc5, which answered "expecting an arithmetic subterm": an error on both cvc5 axes. The
--   encoder refuses it, as it does unary minus over such a value
-- argument: the two sides differ only in which operand of the equality is written first
create table "t" ("n" NUMERIC, "g" INTEGER);
SELECT sum(abs("n")) FROM "t" WHERE "g" = 1;
SELECT sum(abs("n")) FROM "t" WHERE 1 = "g";
