-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-tables
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call of unnest in a select list is read as the call in the FROM only where the SELECT
--   computes its list row by row, and is refused elsewhere (src/unnest.rs, docs/SOUNDNESS.md): only
--   an item that is the call itself is read
-- witness: $1 = {NULL}: A returns NULL, B nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT unnest($1::integer[]) + 1 AS y;
SELECT x + 1 AS y FROM unnest($1::integer[]) AS u (x) WHERE x IS NOT NULL;
