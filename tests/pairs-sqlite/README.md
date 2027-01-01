# Pinned pairs, written in SQLite

Each `.sql` file here is a pair headed `-- dialect: sqlite`, with a truth that is a claim about
**SQLite 3.55.0** with foreign keys enforced, **over rows of the kinds their columns declare**, and
with what every axis said about it when it was last reviewed. They are read and checked exactly as
the pairs in [`tests/pairs`](../pairs/README.md) are, and that file says what a directive, a pinned
word and a failure mean. This one says what is different here.

[SOUNDNESS.md](../../docs/SOUNDNESS.md#a-pair-written-in-sqlite) states what typed rows are, what
the frontend reads of SQLite and what it refuses. These pairs are that section, held in place:

| directory | its pairs | what a failure there means |
|---|---|---|
| `shared/` | the subset the two dialects read alike over typed rows: joins, `IN`, `EXISTS`, aggregates, `CASE`, `COALESCE`, set operations, `WITH`, comparisons of two values of one kind | the SQLite reader lost, or changed, something the Postgres one has |
| `dialect/` | what SQLite reads otherwise and the plan states: a `NULL` sorts first, a name in any case and in any of three kinds of quotes, a number with a point is a float, an integer written out against a float, `JOIN` without `ON`, an alias read first by `ORDER BY`, the row id that is never NULL, strings equal only when identical, a column in parentheses that a derived table names after the column; and SQLite's own spellings of what the plan states: `==`, `IIF`, `IFNULL`, a comma between tables, a name in double quotes that names nothing, `VIRTUAL` and `MATCH` as names | the plan states PostgreSQL's reading of one of them |
| `slices/` | what a `LIMIT` keeps: `LIMIT m, n` as `LIMIT n OFFSET m`, a NULL first where the key ascends, the first row of a sorted column as its `MAX`, and as its `MIN` only where no NULL comes first, groups sorted by an aggregate the select list does not hold, a slice under `EXISTS`, a slice the two queries end in alike whose order leaves no tie, and one a tie can change in a statement spelled twice. Each reading has the pair PostgreSQL's would prove beside it, **not equivalent** to SQLite: `NULLS LAST`, `MIN` of a column that holds NULL or of a key that is no row id, `LIMIT m OFFSET n` | a slice read by PostgreSQL's order of NULLs, or by a count SQLite puts elsewhere |
| `arithmetic/` | what SQLite computes: `+` in either order, a sum that leaves 64 bits and is a float from there on, `+` that is not grouped anew, a quotient of integers that is cut and the ways to write one that is not, NULL of a zero divisor, `AVG` as the float of the sum over the count, a condition as the integer 1 or 0 and a number as a condition, `ROUND` of an integer, a cast to an integer. The pairs PostgreSQL's reading of the text would prove are here **not equivalent**, each with the rows that tell its queries apart: `a + b - b` and `a`, `(a + b) + c` and `a + (b + c)`, `AVG(a)` and `SUM(a) / COUNT(a)`, `SUM(a > 1)` and a count | arithmetic read as the provers' own, which is PostgreSQL's wherever no query fails |
| `strings/` | what SQLite's functions of strings return: a `LIKE` that ignores the case of ASCII letters, as the match of the value in lower case, and equal to `=` on the value in lower case; `LOWER` and `UPPER` of one another; `\|\|` of two strings, NULL of a NULL; `SUBSTR` and `SUBSTRING` as one, from the end, for a negative length, and up to a place `INSTR` computes; each function NULL of a NULL argument alone; a `CAST` of a string as the number it begins with. Beside them the pairs PostgreSQL's reading would prove, **not equivalent** to SQLite: `name LIKE 'ann'` and `name = 'ann'`, a `SUBSTR` from the end and from the start, `REPLACE(x, '', NULL)` and NULL, a `CAST` of a string that spells no number and NULL | `LIKE` read as PostgreSQL's, which tells case apart, or a function of strings read as the PostgreSQL function of its name. These pairs carry `cvc5` pins as well, since `sqleq-cvc5` reads `LIKE`, `\|\|` and `SUBSTRING` by what they mean: it proves `name LIKE 'ann'` equal to `LOWER(name) = 'ann'` and must not prove it equal to `name = 'ann'` |
| `dates/` | what SQLite's date and time functions return: `DATE` of a time value alone as `STRFTIME` under the format it writes; a difference of years as the difference of the integers the two strings spell; a difference of days of the Julian calendar, which is of floats; a pair that holds because a date function is NULL of a NULL, unproved, since no prover is told where one is NULL. Beside them the pairs that are **not equivalent** to SQLite: the year of a string and its first four characters, `DATE(x)` and `x`, a year and its cast to an integer, modifiers in two orders, and `TIME(x)` and `DATETIME` under a modifier against the format each writes, which `subsec` tells apart | a date function read as more than a function of its strings, or told to be NULL of a NULL alone |
| `kinds/` | what SQLite makes of a comparison of two kinds, by the affinity of a column: a number written out as its text beside a column of strings, a string as the number it spells beside a column of numbers, between blanks, with a fraction, in an `IN` list and under `BETWEEN`; an integer against a float written out; a number below every string, where the string spells none or neither side is a column (a year `STRFTIME` writes against a number); a column declared a date above every number, and above a year written as a string, so that no date is between two years; a date column and a string as two strings. Beside them the pairs PostgreSQL's reading would prove, **not equivalent** to SQLite: `pay + 0 = '10'` and `pay = '10'`, `name = 1` and the cast of `name`, a year against a number and its cast, `joined >= '2020'` and the first four characters of `joined` | a comparison of two kinds read as PostgreSQL converts it, or by an affinity the value does not have |
| `groups/` | a column outside the `GROUP BY` that the keys make one value in each group: a column of the table a key joins by its row id, in an `ON` and in `WHERE`; a column `WHERE` holds to a value; a column under a `UNIQUE` key that an equality leaves no NULL in; and with no `GROUP BY`, the column as its `MIN`. Beside them the pairs that are **not equivalent**: the column the keys determine against another string of the group, and the column of a select with no `GROUP BY` against the value `WHERE` holds it to, which the table with no row tells apart | a column read off a group whose rows differ in it, or a column made a key where there is no `GROUP BY` |
| `constraints/` | what SQLite holds a table's rows to: a primary key that holds NULL unless it is the row id or says `NOT NULL`, a `VARCHAR(n)` of any length, a `SMALLINT` of 64 bits, a `FOREIGN KEY` it enforces between columns of one kind, carried as a reference, and one it compares after a conversion, left out; a `CHECK`, left out; a `UNIQUE` index, a key that holds NULLs and that a `FOREIGN KEY` may point at. These pairs carry `cvc5` and `cvc5-bounded` pins, and CI's `cvc5` job runs them and those of `strings/`, `dates/` and `kinds/` | a constraint carried that SQLite does not hold every row to, or one lost on its way to cvc5 |
| `refusals/` | one pair for each construct SQLite gives another meaning than the plan's operator of that name, or than the parser gives the text: two kinds in one comparison where the rows decide what SQLite compares or the plan does not tell a column from a value (a column of numbers against a column of strings, a column of strings against a computed number, an order of a date column and a string column, a `CAST` against a string, a `CAST` to REAL of a column a derived table computes, a string that spells a number with an exponent, a float SQLite writes in 17 digits, a comparison of two kinds beside an `IN` list of columns, an integer column against a float column, two values written out), arithmetic over a string, a quotient or a sum of what integer arithmetic computes, a number where `\|\|`, `LIKE` or `SUBSTR` reads a string, the clock (`'now'` among a date function's arguments or in a derived table, `CURRENT_TIMESTAMP`), a number as a time value, `STRFTIME('%J', x)` and `STRFTIME('%s', x)` in arithmetic, `ABS` of a year, `\|\|` beside arithmetic, a mathematical function (`SQRT` of a negative number, `CEIL` of an integer), a `LIKE` pattern with a backslash or that is no string written out, `GLOB`, `SUBSTR` from a float, a `CAST` to a string, a condition as an operand outside parentheses, a `LIMIT` that is no whole number written out, a `LIMIT` over rows that tie or in no order, a column outside the `GROUP BY` that the keys are not read to make one value (some row's, one under a `UNIQUE` key that holds NULL, one of an outer join, one beside a single `MAX`, one a query in `FROM` computes where there is no `GROUP BY`), a select alias named in `WHERE`, an `ON` that names a table after its join, a `HAVING` of a query with no aggregate among its select items, a name that may be the text of a column a derived table computes with no alias, a name in double quotes that may name something. Most are **equivalent as SQLite reads them** and an error, or another answer, to PostgreSQL; nine are equivalent as PostgreSQL reads them and not as SQLite does (`'1' = 1`, a quotient of `CEIL` of an integer, a `CAST` to REAL of a column a derived table computes, a `COALESCE` over two kinds, `INTERSECT` after `UNION`, an `ON` that names a table after its join, a name that is the text of a derived table's column, and the two slices a tie changes, which carry the rows that tell their queries apart), and three are an error to PostgreSQL and not equivalent to SQLite (a column outside the `GROUP BY` whose rows differ in a group, by SQLite's choice of a row and under a `UNIQUE` key that holds NULL in two rows, and a column a query in `FROM` computes against its `MIN`, which the table with no row tells apart) | the frontend started lowering one. On those twelve that is a false proof in waiting; on the others the pin moves the day the construct is read, and the reading is reviewed against what the SQLite engine found |

## Running them

```sh
# The frontend and the provers need nothing of SQLite: the pair's header names the dialect.
sqleq-check --expect pinned --axes frontend,sqleq-solver tests/pairs-sqlite
# The fuzz axis runs each pair on the SQLite compiled into a sqleq-fuzz built with the `sqlite`
# feature. There is no server to start.
cargo build --release --features sqlite
sqleq-check --expect pinned --axes frontend,fuzz,sqleq-solver tests/pairs-sqlite
# The cvc5 axes, on the pairs that carry their pins (tools/build_cvc5.sh builds sqleq-cvc5):
sqleq-check --expect pinned --axes frontend,cvc5,cvc5-bounded tests/pairs-sqlite/constraints
sqleq-check --expect pinned --axes frontend,cvc5 tests/pairs-sqlite/strings tests/pairs-sqlite/dates tests/pairs-sqlite/kinds
```

`sqleq-check` names the engine to `sqleq-fuzz` from the pair's dialect and from nothing else: a
pair written in SQLite is never run on Postgres, and a `sqleq-fuzz` built without the feature
answers `error` here, not a verdict about another database.

One axis does not read SQLite and says so without being run: `lean` answers
`unsupported`. `--dialect` is refused with `--expect pinned`: a pin names its dialect in the file.

## Adding a pair

The steps of [`tests/pairs`](../pairs/README.md#adding-a-pair), and three more:

1. **Write the pair by hand**, on the invented schema the others share (`team`, `staff`). No pair
   here comes from a benchmark, a corpus or a submission. A pair about a table the two do not
   cover (a key of two columns, a `VARCHAR(3)`) declares its own.
2. **Check the truth on SQLite 3.55.0**, not on Postgres and not from the manual: the fuzz axis
   runs both sides on that SQLite, on typed rows. A `witness:` is a database of typed rows; one
   that needs the text `'abc'` in an `INTEGER` column is no witness here.
3. **For a construct the frontend refuses, pin a pair on which SQLite and PostgreSQL part**: one
   that PostgreSQL's reading of the text would prove and SQLite tells apart, where there is one,
   and else one that is equivalent to SQLite alone. Its `expect frontend: refuse:unsupported` is
   the whole point, and a prover's `no-plan` beside it.

## Last review on every axis

* **frontend**, **sqleq-solver** — this tree, the solver on Z3 5.4.1.
* **fuzz** — `sqleq-fuzz --engine sqlite` of this tree, on the SQLite 3.55.0 it compiles in.
* **cvc5** (`constraints/`, `strings/`, `dates/` and `kinds/`), **cvc5-bounded** (`constraints/` only) — `sqleq-cvc5`
  of this tree on the cvc5 `tools/build_cvc5.sh` pins.
