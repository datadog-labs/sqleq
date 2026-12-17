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
-- origin: issue #419: cvc5 answers sat on this pair with a model in which its own assertions do
--   not hold, and its check-models ended the process over it, so the cvc5 axes had no answer
--   but an error. The driver checks the model itself now, and the pair is one cvc5 does not
--   decide
-- argument: a is NOT NULL, so a > 1 is never NULL and IS NOT TRUE is its negation: B is A with
--   the condition negated and the two branches exchanged
create table "t" ("a" INTEGER NOT NULL, "b" INTEGER);
SELECT abs(CASE WHEN "a" > 1 THEN "b" ELSE abs("b") END) FROM "t";
SELECT abs(CASE WHEN ("a" > 1) IS NOT TRUE THEN abs("b") ELSE "b" END) FROM "t";
