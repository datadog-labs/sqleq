-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: (a + b) + c and a + (b + c) differ where one of them leaves 64 bits on the way: the
--   plan reads arithmetic over a result by the arithmetic that made it, and groups nothing anew
-- witness: t = {(2, 9223372036854775807, -9223372036854775808)}: a + b is the float
--   9223372036854775808.0 and A returns 0.0; b + c is -1 and B returns 1

CREATE TABLE t (a INTEGER, b INTEGER, c INTEGER);
SELECT (a + b) + c FROM t;
SELECT a + (b + c) FROM t;
