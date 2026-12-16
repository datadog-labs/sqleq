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
-- expect lean: no-witness-computed
-- binding: gather-computed
-- origin: #221: the same literal in two rows of a key column: the kernel proves the pair, and the
--   witness check finds no run of the VALUES side that succeeds, so it is not credited
-- argument: both sides insert 'fixed' twice into the primary key and raise 23505, on every run
CREATE TABLE marks (id int, tag text PRIMARY KEY);
INSERT INTO marks (id, tag) VALUES ($1, 'fixed'), ($2, 'fixed');
INSERT INTO marks (id, tag) SELECT * FROM unnest($1::int[], $2::text[]);
