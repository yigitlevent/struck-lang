# F. Glossary

Every term of the book in one sentence, in alphabetical order, with the chapter that explains it. A name in `code` is a word of the language or of the tools.

## A

- **`alloc`**: the effect of a function that asks for heap memory, directly or through a call. [Chapter 10](10-effects.md).
- **Allocation**: asking for heap memory while the program runs; `Vec`, `String` and `Box` do it. [Chapter 7](07-lists-and-text.md).
- **API**: the exported functions and the types of a package, which other code can use. [Chapter 15](15-the-compiler-as-a-tool.md).
- **Arc**: an owner that several threads share, whose value is read-only. [Chapter 16](16-shared-ownership-and-threads.md).
- **Argument mark**: the `mut` or `move` written at a call to show what the function does with that argument. [Chapter 5](05-ownership.md).
- **Arm**: one pattern and its block in a `match`. [Chapter 4](04-your-own-types.md).
- **`assert`**: a statement of a test that fails the test when its condition is false. [Chapter 14](14-tests.md).
- **Asset**: a file carried inside the program, named in `struck.json`. [Chapter 1](01-a-first-project.md).

## B

- **Binding**: a name tied to a value by `let`. [Chapter 2](02-values-and-bindings.md).
- **Borrow**: letting a function use a value for a while without taking it; it ends at the last use. [Chapter 6](06-borrows-and-views.md).
- **Bound**: a trait that a type parameter must implement, written `T: Ord`. [Chapter 12](12-traits-and-generics.md).
- **Box**: an owner of one value on the heap. [Chapter 7](07-lists-and-text.md).
- **Budget**: the limit of bytes and items on a SAI answer. [Appendix B](b-how-sai-works.md).
- **Build mode**: `debug`, `release` or `small`, which set how much `struck build` optimizes. [Appendix A](a-commands.md).

## C

- **Capture**: a value a closure keeps from the function around it. [Chapter 9](09-pipelines.md).
- **Catalog**: the list of every diagnostic code with its rule, which `struck explain` reads. [Appendix C](c-diagnostics.md).
- **Check**: the compiler's pass over a project that finds every diagnostic and builds nothing; `struck check`. [Chapter 1](01-a-first-project.md).
- **Clone**: an explicit copy of a value that owns memory, made with `.clone()`. [Chapter 5](05-ownership.md).
- **Closure**: a function value that captures values from where it is written. [Chapter 9](09-pipelines.md).
- **Code (diagnostic)**: a letter and four digits such as `T0002`; the letter is the stage and the number names one rule. [Chapter 1](01-a-first-project.md).
- **Column**: the storage of one field of a `table`, for every row. [Chapter 8](08-tables.md).
- **Continuation**: the token that gets the rest of a SAI answer that a budget cut. [Appendix B](b-how-sai-works.md).
- **Copy**: a type whose values are duplicated by use, such as a number, so that a move leaves the old name valid. [Chapter 5](05-ownership.md).

## D

- **Destructor**: the code that runs when an owned value is destroyed; it frees what the value holds. [Chapter 7](07-lists-and-text.md).
- **Diagnostic**: one message of the compiler with a place, a severity, a code and a rule. [Chapter 1](01-a-first-project.md).
- **`drop`**: destroying a value before the end of its scope. [Chapter 7](07-lists-and-text.md).
- **`dyn`**: a type for a value whose trait is known and whose type is chosen at run time. [Chapter 12](12-traits-and-generics.md).

## E

- **Effect**: something a function may do, such as `alloc`, `panic` or `io`, which the compiler computes. [Chapter 10](10-effects.md).
- **`@effects`**: the attribute that states effects where there is no body to read, such as a trait method or an `extern` item. [Chapter 10](10-effects.md).
- **Exhaustive**: covering every variant, as a `match` must. [Chapter 4](04-your-own-types.md).
- **`export`**: the word that makes a function or a value visible to other modules. [Chapter 13](13-modules-and-packages.md).
- **`extern`**: a block that declares what C provides or what Struck gives to C. [Chapter 17](17-calling-c.md).

## F

- **Field**: a named part of a record, or a column of a table. [Chapter 4](04-your-own-types.md).
- **Fusion**: the compiler turning a chain of pure steps into one loop with no list between the steps. [Chapter 9](09-pipelines.md).

## G

- **Generic**: a function or type written for any type that meets its bounds, such as `Vec<T>`. [Chapter 12](12-traits-and-generics.md).

## H

- **Heap**: the memory a program asks for while it runs and frees when the owner is destroyed. [Chapter 7](07-lists-and-text.md).

## I

- **`import`**: the declaration that brings a name of another module into scope. [Chapter 13](13-modules-and-packages.md).
- **Inference**: the compiler working out a type, a mode, an effect or a view that the text leaves out. [Chapter 2](02-values-and-bindings.md).

## K

- **Kind (of a package)**: `binary` for a program you run, or `library` for code that others use. [Chapter 13](13-modules-and-packages.md).

## L

- **Layout**: the size, alignment and place of each field or column of a type. [Chapter 8](08-tables.md).
- **`let`**: the word that declares a value or a function. [Chapter 2](02-values-and-bindings.md).
- **`let mut`**: a binding whose value can change. [Chapter 2](02-values-and-bindings.md).
- **Lint**: a warning about code that is legal but can be better. [Appendix C](c-diagnostics.md).
- **Lock file**: `struck-lock.json`, which pins the exact versions of the dependencies. [Chapter 13](13-modules-and-packages.md).

## M

- **Manifest**: `struck.json`, which names the project, its kind, its target, its scripts and its dependencies. [Chapter 13](13-modules-and-packages.md).
- **`match`**: the expression that runs the arm for the variant a value has. [Chapter 4](04-your-own-types.md).
- **Method**: a function declared in an `impl` and called on a value, as `p.sum()`. [Chapter 4](04-your-own-types.md).
- **Mode**: what a parameter lets the function do with its argument: read, `mut` or `move`. [Chapter 5](05-ownership.md).
- **Module**: a pair of files with one name, `types/NAME.srd` for what exists and `src/NAME.sr` for what it does. [Chapter 3](03-functions.md).
- **Move**: giving a value to a new owner; the old name can no longer be used. [Chapter 5](05-ownership.md).
- **`mut`**: the word that marks a parameter, an argument or a receiver that is changed. [Chapter 5](05-ownership.md).
- **`mut this`**: the receiver of a method that changes its value. [Chapter 4](04-your-own-types.md).

## N

- **Nesting**: blocks inside blocks; past 5 levels the compiler warns. [Chapter 2](02-values-and-bindings.md).

## O

- **Operation (SAI)**: one question the compiler answers, such as `symbol.inspect`. [Appendix B](b-how-sai-works.md).
- **Overflow**: an integer result that doesn't fit its type; it stops the program. [Chapter 2](02-values-and-bindings.md).
- **Overlay**: source text given to a SAI request in place of the file on disk. [Appendix B](b-how-sai-works.md).
- **Owner**: the one name a value belongs to, which frees it when its scope ends. [Chapter 5](05-ownership.md).
- **Ownership**: the rule that every value has exactly one owner. [Chapter 5](05-ownership.md).

## P

- **Package**: a project with its manifest, which other projects can depend on. [Chapter 13](13-modules-and-packages.md).
- **Panic**: an unrecoverable failure that prints a report and aborts the program. [Chapter 11](11-errors.md).
- **Parallel loop**: a `parallel for` over a table that runs its iterations on several threads. [Chapter 16](16-shared-ownership-and-threads.md).
- **Pattern**: the shape an arm of a `match` or a `let` takes a value apart with. [Chapter 4](04-your-own-types.md).
- **Pipeline**: values passed through steps with `|>`. [Chapter 9](09-pipelines.md).
- **Prelude**: the names, such as `Vec`, `String` and `Option`, that every file sees with no `import`. [Chapter 13](13-modules-and-packages.md).
- **Pure**: a function with no effects. [Chapter 10](10-effects.md).

## R

- **`Rc`**: an owner that several parts of one thread share, whose value is read-only. [Chapter 16](16-shared-ownership-and-threads.md).
- **Receiver**: the value a method is called on, named `this`. [Chapter 4](04-your-own-types.md).
- **Record**: a type that groups named fields, `type Point = { x: i32; y: i32; }`. [Chapter 4](04-your-own-types.md).
- **Repair**: the edit that a diagnostic proves fixes it; `struck fix` applies one that is the only choice. [Appendix A](a-commands.md).
- **`Result`**: the type of a call that can fail, `Ok` with a value or `Err` with an error. [Chapter 11](11-errors.md).
- **`Row<T>`**: a view of one row of a table. [Chapter 8](08-tables.md).
- **Rule**: the name of the language rule that a diagnostic breaks, such as `ownership.use_after_move`. [Chapter 1](01-a-first-project.md).

## S

- **SAI**: the Struck Agent Interface, the set of questions the compiler answers, used by the commands, the editor and agents. [Appendix B](b-how-sai-works.md).
- **Scope**: the part of a program where a name exists; the owner's scope decides when its value is destroyed. [Chapter 5](05-ownership.md).
- **Send**: the property of a type whose values can move to another thread. [Chapter 16](16-shared-ownership-and-threads.md).
- **Session (SAI)**: one run of `struck --stdio`, with one project root. [Appendix B](b-how-sai-works.md).
- **Slice**: `Slice<T>`, a view of a run of elements. [Chapter 6](06-borrows-and-views.md).
- **Snapshot**: the hash that says which state of the project a SAI answer was computed from. [Appendix B](b-how-sai-works.md).
- **`str`**: a view of text. [Chapter 7](07-lists-and-text.md).
- **`String`**: text that the program owns and can grow. [Chapter 7](07-lists-and-text.md).
- **Structure of arrays**: storing each field of many records in its own column; what a `table` does. [Chapter 8](08-tables.md).
- **Sync**: the property of a type that several threads can read at once. [Chapter 16](16-shared-ownership-and-threads.md).

## T

- **Table**: a collection of rows stored one column per field, declared with `table`. [Chapter 8](08-tables.md).
- **Target**: the platform a program is built for, such as `x86_64-unknown-linux-gnu`. [Chapter 1](01-a-first-project.md).
- **Test**: a `test "name" { … }` block that `struck test` runs. [Chapter 14](14-tests.md).
- **`this`**: the receiver in a method's body and signature. [Chapter 4](04-your-own-types.md).
- **Thread**: a path of execution that runs beside others. [Chapter 16](16-shared-ownership-and-threads.md).
- **Trait**: a set of methods that types can implement. [Chapter 12](12-traits-and-generics.md).
- **`try`**: the pipeline stage that gives the value of an `Option` or `Result`, or returns the failure at once. [Chapter 11](11-errors.md).
- **Tuple**: a value of two or more parts without names, `(a, b)`. [Chapter 4](04-your-own-types.md).
- **Type**: what a value is, which decides what can be done with it. [Chapter 2](02-values-and-bindings.md).

## U

- **Union**: a type that is one of several variants, each with its own fields. [Chapter 4](04-your-own-types.md).
- **`unsafe`**: a block where the program does what the compiler can't check, such as calling C. [Chapter 17](17-calling-c.md).

## V

- **Variant**: one of the alternatives of a union. [Chapter 4](04-your-own-types.md).
- **`Vec<T>`**: a list that the program owns and can grow. [Chapter 7](07-lists-and-text.md).
- **View**: a value that refers to a part of another value without owning it; `str`, `Slice<T>`, `Row<T>` and `View<T>`. [Chapter 6](06-borrows-and-views.md).

## W

- **Warning**: a diagnostic that doesn't stop a build. [Chapter 1](01-a-first-project.md).
- **`when`**: the section of an `impl` that implements one trait. [Chapter 12](12-traits-and-generics.md).
