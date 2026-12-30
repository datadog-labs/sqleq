-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #534: a value read from a row has no spelling to hold it to, so a pair that stores
--   one where a RETURNING expression reads it again is refused (docs/SOUNDNESS.md)
-- witness: t = {(2.0, 2.00)}: A returns '2.0', B returns '2.00'
create table "t" ("n" NUMERIC, "m" NUMERIC);
UPDATE t SET n = n WHERE n = m RETURNING n::text;
UPDATE t SET n = m WHERE n = m RETURNING n::text;
