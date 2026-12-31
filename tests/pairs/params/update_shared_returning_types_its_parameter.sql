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
-- origin: issue #582: a RETURNING list the two statements share is compared as text and not
--   lowered; n < $1 in it makes $1 a numeric in B, and the coalesce in A's WHERE, read first, an
--   integer, so the list divides two ways
-- witness: t = {(1, 1, 0.5)}, $1 = 3: A returns (true, 1) and B returns (true, 1.5)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
UPDATE t SET a = 1 WHERE id > coalesce($1, 0) * 0 RETURNING n < $1, $1 / 2;
UPDATE t SET a = 1 WHERE id > 0 RETURNING n < $1, $1 / 2;
