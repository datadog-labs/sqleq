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
-- origin: issue #582: the RETURNING list the two statements share is the only part of either
--   that names $1, so it is typed there in both
-- argument: id > 0 is 0 < id, so the two statements update the same rows to the same values and
--   return the same list of them
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
UPDATE t SET a = 1 WHERE id > 0 RETURNING n < $1;
UPDATE t SET a = 1 WHERE 0 < id RETURNING n < $1;
