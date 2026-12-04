-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL reads an ORDER BY of a grouped select without a LIMIT too, and rejects one that
--   sorts by a value that is not one in each group. `name` is one: the key `id` is the primary key.
--   So MySQL runs A, and the order, without a LIMIT, changes no row it returns
-- argument: A is B sorted

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, COUNT(*) AS n FROM staff GROUP BY id ORDER BY name;
SELECT id, COUNT(*) AS n FROM staff GROUP BY id;
