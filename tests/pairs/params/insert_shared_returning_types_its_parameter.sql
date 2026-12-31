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
-- origin: issue #582: as update_shared_returning_types_its_parameter, for an INSERT, whose
--   source is read before its RETURNING list
-- witness: t = {(1, 1, 0.5)}, u = {}, $1 = 3: A returns (true, 1) and B returns (true, 1.5)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
CREATE TABLE u (k integer PRIMARY KEY, n numeric);
INSERT INTO u (k, n) SELECT a + coalesce($1, 0) * 0, 1 FROM t RETURNING n < $1, $1 / 2;
INSERT INTO u (k, n) SELECT a, 1 FROM t RETURNING n < $1, $1 / 2;
