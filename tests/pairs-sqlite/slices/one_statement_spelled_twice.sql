-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: a slice a tie can change is read where the two queries are one statement spelled
--   twice: alike but for the case and the quotes of a name, the names the tables go by and the
--   words AS, INNER and ASC. SQLite compiles the two to one program, which keeps the same rows
--   twice, whichever of the rows that tie those are. The same join written the other way round
--   is another statement (refusals/a_limit_over_rows_that_tie.sql)
-- argument: the two texts are one statement to SQLite, and one program over one database
--   returns one result

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.name FROM staff AS s INNER JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC, s.rate ASC LIMIT 1;
select `staff`.`name` from `staff` join [team] on `staff`.`name` = `team`.`title` order by `staff`.`pay` desc, `staff`.`rate` limit 1;
