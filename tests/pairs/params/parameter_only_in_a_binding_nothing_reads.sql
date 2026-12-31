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
-- origin: issue #582: $1 is named in the binding nothing reads and nowhere else, so nothing
--   reads the type it has
-- argument: a > 0 is 0 < a, and nothing reads the binding
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
WITH c AS (SELECT id FROM t WHERE n < $1) SELECT a FROM t WHERE a > 0;
WITH c AS (SELECT id FROM t WHERE n < $1) SELECT a FROM t WHERE 0 < a;
