-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: PR #306 review: an ISO date literal became the day it names, the integer 1 here, and a date compared equal to an integer
-- witness: t = {(0)}: A returns the date 1970-01-02, B the integer 1, and Postgres has no date = integer
CREATE TABLE t (a INTEGER);
SELECT DATE '1970-01-02' FROM t;
SELECT 1 FROM t;
