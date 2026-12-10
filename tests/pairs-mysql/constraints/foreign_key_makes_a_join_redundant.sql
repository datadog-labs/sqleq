-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5-bounded: no-model
-- cvc5-bound: 2
-- origin: issue #408: a FOREIGN KEY of a pair written in MySQL did not reach cvc5, whose model
--   broke it (`p=[] c=[(-1,2)]`). cvc5 does not answer this join within the time, as for the same
--   pair written in PostgreSQL (tests/pairs/constraints/foreign_key_makes_a_join_redundant.sql),
--   so it carries no cvc5 pin, and its cvc5-bounded pin is at 2 rows a table, which cvc5 answers in
--   time; foreign_key_makes_not_exists_empty.sql is the form cvc5 proves
-- argument: every row of c names a row of p by its key, so the join keeps every row of c once

CREATE TABLE `p` (`id` INT NOT NULL, PRIMARY KEY (`id`));
CREATE TABLE `c` (`id` INT NOT NULL, `pid` INT NOT NULL, PRIMARY KEY (`id`),
  FOREIGN KEY (`pid`) REFERENCES `p` (`id`));
SELECT c.id FROM c JOIN p ON p.id = c.pid;
SELECT id FROM c;
