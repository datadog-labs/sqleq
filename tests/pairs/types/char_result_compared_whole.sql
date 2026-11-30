-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #331: sqleq-fuzz read each value of a char(n) result back through a cast to
--   `character`, which is character(1), and compared the two columns by their first character
-- witness: t = {(1, 'a')}: A returns 'a' and B 'ax'
create table "t" ("id" INTEGER PRIMARY KEY, "c" CHAR(5) NOT NULL);
SELECT "c" FROM "t" WHERE "c" <> '';
SELECT ("c" || 'x')::char(5) FROM "t" WHERE "c" <> '';
