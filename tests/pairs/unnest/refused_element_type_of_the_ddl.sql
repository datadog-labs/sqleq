-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-tables
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a parameter's array of a type the DDL declares has no table of the plan, which types a
--   column by a predefined name only, and is refused (src/unnest.rs)
-- witness: $1 = {NULL}: A returns NULL, B nothing
CREATE TYPE mood AS ENUM ('sad', 'ok');
CREATE TABLE t (id bigint PRIMARY KEY, m mood);
SELECT x FROM unnest($1::mood[]) AS u (x);
SELECT x FROM unnest($1::mood[]) AS u (x) WHERE x IS NOT NULL;
