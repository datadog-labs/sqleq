-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #379, point 1: the plan typed COALESCE(d, NULL::timestamp) VARBINARY, sqleq-cvc5 read the NULL as the NULL of any type, and the call was the date beside it, proved equal to d
-- witness: t = {(1, '1970-01-02')}: A returns the timestamp 1970-01-02 00:00:00, B the date 1970-01-02, and Postgres never returns the two as one column
CREATE TABLE t (a INTEGER, d DATE);
SELECT COALESCE(d, NULL::timestamp) FROM t;
SELECT d FROM t;
