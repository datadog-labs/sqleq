-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the position is the key of a call's table: no two rows of a call have one position
--   (src/unnest.rs)
-- argument: WITH ORDINALITY numbers the rows 1, 2, .., so DISTINCT drops none
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT n FROM unnest($1::integer[]) WITH ORDINALITY AS u (x, n);
SELECT DISTINCT n FROM unnest($1::integer[]) WITH ORDINALITY AS u (x, n);
