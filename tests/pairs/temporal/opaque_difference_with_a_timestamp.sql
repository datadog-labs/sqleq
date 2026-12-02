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
-- origin: issue #379, point 2: now() - ts is a function named after its operand types and typed VARBINARY, which sqleq-cvc5 took for arithmetic it interprets and refused over the timestamp
CREATE TABLE t (a INTEGER, ts TIMESTAMP);
SELECT now() - ts FROM t;
SELECT now() - ts FROM t WHERE true;
