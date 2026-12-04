-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL reads an ORDER BY with a LIMIT or without one, and rejects A, whose key `id` is a
--   column of both tables (ERROR 1052). An ORDER BY without a LIMIT changes no row the query
--   returns, and the PostgreSQL frontend drops it unread: read that way the pair is equivalent.
--   The dialect reads the key first, and refuses one it cannot read
-- witness: MySQL rejects A; B returns the names of the staff in a team

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.name FROM staff s JOIN team t ON s.team = t.id ORDER BY id;
SELECT s.name FROM staff s JOIN team t ON s.team = t.id;
