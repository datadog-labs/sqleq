-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: error
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #583: $1 is a numeric in A and an integer in B, and the product of an integer
--   is the product of the numeric equal to it: only a division and a function tell the two apart
-- argument: AND commutes, and where both statements run $1 is an integer value, whose product
--   and comparison are the same numbers computed as a numeric and as an integer
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT a FROM t WHERE n < $1 AND $1 * 2 > a;
SELECT a FROM t WHERE $1 * 2 > a AND n < $1;
