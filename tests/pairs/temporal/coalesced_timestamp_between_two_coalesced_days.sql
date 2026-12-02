-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: PR #306 second review: a timestamp and a day compared through two VARBINARY COALESCEs, with no conversion between them, read as 1 < ts < 2 over Int and proved the filter empty
-- witness: t = {(7, '1970-01-02 12:00:00')}: A returns 7, B no row
CREATE TABLE t (a INTEGER, ts TIMESTAMP);
SELECT a FROM t WHERE COALESCE(ts) > COALESCE(DATE '1970-01-02') AND COALESCE(ts) < COALESCE(DATE '1970-01-03');
SELECT a FROM t WHERE false;
