-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #582: the ON CONFLICT clause the two statements share is the only part of
--   either that names $1, so it is typed there in both
-- argument: the two column lists name the same columns with the same values, so the two
--   statements insert the same row and settle its conflict by the same clause
CREATE TABLE u (k integer PRIMARY KEY, n numeric);
INSERT INTO u (k, n) VALUES (1, 1) ON CONFLICT (k) DO UPDATE SET n = $1;
INSERT INTO u (n, k) VALUES (1, 1) ON CONFLICT (k) DO UPDATE SET n = $1;
