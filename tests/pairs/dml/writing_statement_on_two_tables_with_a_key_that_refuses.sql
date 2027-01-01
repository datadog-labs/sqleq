-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: a foreign key with no action between two tables one statement writes writes nothing:
--   it refuses, and a statement that errors is outside the claim (docs/SOUNDNESS.md, "Several
--   statements that write")
-- argument: both delete the rows of c that refer to a row of p with g = 1, and those rows of p
CREATE TABLE p (id bigint PRIMARY KEY, g integer);
CREATE TABLE c (id bigint PRIMARY KEY, pid bigint REFERENCES p (id));
WITH kids AS (DELETE FROM c WHERE pid IN (SELECT id FROM p WHERE g = 1)) DELETE FROM p WHERE g = 1;
WITH kids AS (DELETE FROM c USING p WHERE c.pid = p.id AND p.g = 1) DELETE FROM p WHERE 1 = g;
