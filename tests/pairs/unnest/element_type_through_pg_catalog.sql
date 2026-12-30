-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-tables
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a predefined type written through pg_catalog is the type its bare name is, and its call
--   the same table (src/unnest.rs)
-- argument: pg_catalog.int4 is integer
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT x FROM unnest($1::integer[]) AS u (x) WHERE x > 0;
SELECT x FROM unnest($1::pg_catalog.int4[]) AS u (x) WHERE x > 0;
