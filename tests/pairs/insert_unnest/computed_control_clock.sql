-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: proved-gather-generated
-- binding: gather-generated
-- origin: #221's control: with now() alone in the cell, the pair keeps the generated-cell claim

CREATE TABLE t (id int PRIMARY KEY, expires_at timestamptz);
INSERT INTO t (id, expires_at) VALUES ($1, now()), ($2, now());
INSERT INTO t (id, expires_at) SELECT * FROM unnest($1::int[], $2::timestamptz[]);
