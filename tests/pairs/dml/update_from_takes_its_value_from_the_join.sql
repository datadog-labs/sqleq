-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). The pair that pinned the refusal this was before (#68):
--   u has no key, so the assumption is not provable, and the two values differ besides
-- witness: t = {(1, 1)}; u = {(5, 1)}: A leaves (1, 5), B leaves (1, 1)
create table "t" ("id" INTEGER, "a" INTEGER);
create table "u" ("id" INTEGER, "a" INTEGER);
UPDATE t SET a = u.id FROM u WHERE t.a = u.a;
UPDATE t SET a = 1 WHERE EXISTS (SELECT 1 FROM u WHERE t.a = u.a);
