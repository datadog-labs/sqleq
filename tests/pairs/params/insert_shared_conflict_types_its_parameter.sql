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
-- origin: issue #582: an ON CONFLICT clause the two statements share is compared as text and
--   not lowered; u.n < $1 in it makes $1 a numeric in A, and the coalesce in B's VALUES, read
--   first, an integer
-- witness: u = {(1, 0.5)}, $1 = 3: A leaves (1, 1.5) and B leaves (1, 1)
CREATE TABLE u (k integer PRIMARY KEY, n numeric);
INSERT INTO u (k, n) VALUES (1, 1) ON CONFLICT (k) DO UPDATE SET n = CASE WHEN u.n < $1 THEN $1 / 2 ELSE 0 END;
INSERT INTO u (k, n) VALUES (1 + coalesce($1, 0) * 0, 1) ON CONFLICT (k) DO UPDATE SET n = CASE WHEN u.n < $1 THEN $1 / 2 ELSE 0 END;
