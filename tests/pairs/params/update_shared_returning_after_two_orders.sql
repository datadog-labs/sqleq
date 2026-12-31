-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #583: both statements name $1 before the RETURNING list they share, in two
--   orders: n < $1 comes first in A, a numeric, and $1 > 0 in B, an integer, and the list
--   divides what it finds
-- witness: t = {(1, 1, 0.5)}, $1 = 3: A returns 1.5 and B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
UPDATE t SET a = 1 WHERE n < $1 AND $1 > 0 RETURNING $1 / 2;
UPDATE t SET a = 1 WHERE $1 > 0 AND n < $1 RETURNING $1 / 2;
