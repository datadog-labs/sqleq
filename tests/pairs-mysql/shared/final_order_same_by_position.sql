-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: issue #474: one ordering spelled two ways is still one. A key by name, by position and
--   by its table are the same returned column, so the proof of the rows is a proof of the list
-- argument: ORDER BY 1 is ORDER BY the first select item, staff.id

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, name FROM staff ORDER BY staff.id;
SELECT id, name FROM staff ORDER BY 1;
