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
-- origin: issue #379, point 2: the plan typed GREATEST(d, d2) VARBINARY, so its difference with a date was a function typed VARBINARY, which sqleq-cvc5 took for arithmetic it interprets and refused
CREATE TABLE t (a INTEGER, d DATE, d2 DATE);
SELECT GREATEST(d, d2) - d FROM t;
SELECT GREATEST(d, d2) - d FROM t WHERE true;
