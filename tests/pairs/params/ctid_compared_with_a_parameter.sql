-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a parameter compared with `ctid` is a `tid`; sqleq-fuzz gave it a digit, which is no
--   `tid`, and reported an error
-- argument: = is symmetric
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
DELETE FROM t WHERE ctid = $1;
DELETE FROM t WHERE $1 = ctid;
