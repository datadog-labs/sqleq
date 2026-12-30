-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the plan says of a position that it is a key and not NULL, and not that positions are 1,
--   2, .. (src/unnest.rs): a pair the plan cannot decide
-- argument: WITH ORDINALITY numbers the rows from 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.x FROM unnest($1::integer[]) WITH ORDINALITY AS u (x, n) WHERE u.n >= 1;
SELECT u.x FROM unnest($1::integer[]) AS u (x);
