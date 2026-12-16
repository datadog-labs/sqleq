-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #234: what is kept of numeric arithmetic when a prover is not to read it as the real numbers'. QED is asked
--   about a plan in which a numeric sum or product is a function, its operands in one order
-- argument: + and * over a numeric commute on NaN and the infinities as on every other value: NaN + n and n + NaN are NaN
CREATE TABLE gauge (id int PRIMARY KEY, n int, amt numeric);
SELECT id FROM gauge WHERE amt + n > 5 AND amt * n < 7;
SELECT id FROM gauge WHERE n + amt > 5 AND n * amt < 7;
