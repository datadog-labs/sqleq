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
-- origin: issue #56 (control), after issue #234: a decimal that is exactly an f32 with a numerator and
--   denominator that fit an i32 stays a constant, so a prover knows which number it is. With no
--   arithmetic over the numeric, which QED is no longer asked to compute. The same pair over 0.1,
--   which is no such f32 and is a constant of its own, is not proved
-- argument: 2^-30 is greater than 0, so a row whose x is 2^-30 passes the second filter too
create table "t" ("x" NUMERIC);
SELECT "x" FROM "t" WHERE "x" = 0.000000000931322574615478515625;
SELECT "x" FROM "t" WHERE "x" = 0.000000000931322574615478515625 AND "x" > 0;
