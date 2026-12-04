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
-- origin: issue #379, point 2: the plan typed COALESCE(d, d2) VARBINARY and converted the date literal to it, and sqleq-cvc5 refused the pair as a date meeting another type
CREATE TABLE t (a INTEGER, d DATE, d2 DATE);
SELECT a FROM t WHERE COALESCE(d, d2) = DATE '1970-01-02';
SELECT a FROM t WHERE DATE '1970-01-02' = COALESCE(d, d2);
