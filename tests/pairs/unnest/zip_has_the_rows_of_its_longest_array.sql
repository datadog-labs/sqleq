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
-- origin: the tables of two calls are not tied to each other, though they name the same parameters
--   (src/unnest.rs): a pair the plan cannot decide
-- argument: unnest of two arrays returns a row for each position of the longer one
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT count(*) FROM unnest($1::integer[], $2::text[]);
SELECT greatest((SELECT count(*) FROM unnest($1::integer[])), (SELECT count(*) FROM unnest($2::text[])));
