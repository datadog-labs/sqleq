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
-- expect lean: proved-gather-computed
-- binding: gather-computed
-- origin: #221: literal VALUES cells, against an unnest side that supplies an array for each

CREATE TABLE jobs (id int PRIMARY KEY, state text NOT NULL, attempts int);
INSERT INTO jobs (id, state, attempts) VALUES ($1, 'queued', 0), ($2, 'queued', 0);
INSERT INTO jobs (id, state, attempts) SELECT * FROM unnest($1::int[], $2::text[], $3::int[]);
