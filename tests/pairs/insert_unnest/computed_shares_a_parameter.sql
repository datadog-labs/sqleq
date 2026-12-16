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
-- expect lean: unsupported
-- binding: gather-computed
-- origin: #221: a computed VALUES cell that reads a parameter a plain cell also writes is refused: with
--   computed cells the parameters must be $1, $2, … in reading order, each once
-- argument: the unnest side's first array is the names and its second what lower() gave for each,
--   so it inserts the same two rows
CREATE TABLE tags (name text PRIMARY KEY, folded text);
INSERT INTO tags (name, folded) VALUES ($1, lower($1)), ($2, lower($2));
INSERT INTO tags (name, folded) SELECT * FROM unnest($1::text[], $2::text[]);
