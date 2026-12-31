-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: a scan of a table another inherits from reads that table's heap too, and a place in
--   one is a place in the other, so `ctid` is no key of it
-- witness: par = {(10, 1)} and chi = {(20, 2, 0)}, each the first row of its heap, on PostgreSQL
--   17.11 and 18.7: A returns (0,1) twice, B returns it once
CREATE TABLE par (id bigint, a integer);
CREATE TABLE chi (x integer) INHERITS (par);
SELECT ctid FROM par;
SELECT DISTINCT ctid FROM par;
