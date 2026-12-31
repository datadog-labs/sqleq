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
-- origin: `ctid` is a `tid`, whose `=` is identity, so its cast to text is a function of the
--   value; the cast was refused as one that may tell two equal values apart
-- argument: the two filter the same rows of t by the same three conditions, before the
--   binding is read or after, and return the same two columns of them
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
WITH w AS (SELECT ctid::text AS place, * FROM t WHERE 1 <= id AND id < 9) SELECT place, a FROM w WHERE b = 3;
WITH w AS (SELECT ctid::text AS place, * FROM t WHERE (1 <= id AND id < 9) AND b = 3) SELECT place, a FROM w;
