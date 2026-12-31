-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two slices are one table only where they have the same keys and counts and their sources
--   are proved to return the same rows (src/opaque.rs); here they differ, and cvc5 is still
--   preprocessing the two sources at their limit (#514). sqleq-cvc5 asks about two sources in a
--   process it ends, so the pair is refused and does not run out of its time (#562, docs/CVC5.md,
--   "A row slice with no term")
-- witness: team = {(1, 'x')}, staff = {(1, 1, 'y')}, $1 = 1: A returns y, B returns x
CREATE TABLE team (id integer PRIMARY KEY, title text);
CREATE TABLE staff (id integer PRIMARY KEY, team integer, name text);
SELECT s.name FROM (SELECT name FROM staff WHERE team = 1 ORDER BY name LIMIT $1) AS s;
SELECT s.title FROM (SELECT title FROM team JOIN staff ON team.id = staff.team WHERE team.id = 1 ORDER BY title LIMIT $1) AS s;
