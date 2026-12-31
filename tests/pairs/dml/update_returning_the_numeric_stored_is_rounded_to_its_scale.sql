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
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); the near miss: a numeric(10,2) column rounds a value to two digits as it stores it
-- witness: m = {(1, 0.5)}, $1 = 1: both store 2.01 in n; A returns 2.01 and B returns 2.005
CREATE TABLE m (id bigint PRIMARY KEY, n numeric(10,2));
UPDATE m SET n = 2.005 WHERE id = $1 RETURNING n;
UPDATE m SET n = 2.005 WHERE id = $1 RETURNING 2.005;
