# §11.02 Backend strategy

[04 Compiler and targets](../index.md) · [Design documents](../../00-intro.md)

The compiler has its own language frontend and semantic and IR layers, and uses LLVM for native code generation. Generic code is monomorphized by default; binary-size growth is reported but does not force type erasure. The compiler preserves enough source and type information to support high-quality diagnostics and debugging.

WebAssembly compilation is required. The IR stays backend-neutral: LLVM's WebAssembly backend is evaluated against the correctness and performance goals, and a dedicated backend is prototyped if benchmarks show a meaningful gap ([§16.05 WebAssembly backend](../../07-validation/16.05-webassembly-backend.md)).

Lowering turns a checked program into a typed IR; the LLVM backend reads the IR and `clang` builds it with a small C runtime. Native runs match the interpreter's results, printed lines, destruction order and abort reports.

## Pages

The backend:

1. [Native backend contract](./11.02.01-native-backend-contract.md): driving LLVM, the target, the C runtime, lowering errors, what lowering covers.
2. [Artifacts and symbols](./11.02.02-artifacts-and-symbols.md): ELF objects, symbol mangling and visibility, the C ABI at the boundary, linking, every symbol form.
3. [Emission and output](./11.02.03-emission-and-output.md): deterministic output, the emitter, generated glue, the entry point and the comparison harness.
4. [Debug information and stack traces](./11.02.04-debug-information-and-stack-traces.md): DWARF 5 and `STRUCK_BACKTRACE`.
5. [Typed IR](./11.02.05-typed-ir.md): modules, functions, places, ABI attributes, the text form and the verifier.

Lowering, one page per kind of value or construct:

6. [Scalars, evaluation order and globals](./11.02.06-scalars-evaluation-order-and-globals.md): reach, nested functions, left-to-right evaluation, arithmetic checks, casts, globals.
7. [Records, unions and methods](./11.02.07-records-unions-and-methods.md): layout, literals, `@align`, discriminants, receivers.
8. [Destruction](./11.02.08-destruction.md): destruction order and drop elaboration.
9. [Two move analyses](./11.02.09-two-move-analyses.md): the ownership pass and drop elaboration, and how tests compare them.
10. [Generics and trait calls](./11.02.10-generics-and-trait-calls.md): instances, calls through bounds, default methods.
11. [Function values and closures](./11.02.11-function-values-and-closures.md): function pointers, environments, partial applications, closures called once.
12. [`dyn` values and vtables](./11.02.12-dyn-values-and-vtables.md): `dyn`, `Box<dyn>`, vtable layout.
13. [Operators, `try`, pipelines and prelude methods](./11.02.13-operators-try-pipelines-and-prelude-methods.md): comparisons, `Option` and `Result`, methods of numbers.
14. [Boxes, arenas and allocation](./11.02.14-boxes-arenas-and-allocation.md): `Box`, `Arena`, the `try` forms, the allocation budget.
15. [`Vec`, `String`, slices and indexing](./11.02.15-vec-string-slices-and-indexing.md): `RawBuffer`, operations lowered at the call, bounds checks.
16. [Primitives and the prelude](./11.02.16-primitives-and-the-prelude.md): the six compiler-known types, placeholders, `KNOWN`, `READ_THROUGH`, one prelude for both backends.
17. [Tables](./11.02.17-tables.md): the header, one allocation for every column, row views, flattened fields.
18. [Tables of unions and handles](./11.02.18-tables-of-unions-and-handles.md): sub-tables per variant, `RawHandles`.
19. [Shared blocks, cells and atomics](./11.02.19-shared-blocks-cells-and-atomics.md): `RawShared`, `RawCell`, the IR's atomic forms.
20. [Threads and `parallel for`](./11.02.20-threads-and-parallel-for.md): the runtime and threads, `RawThread`, `struck_parallel_for`.
21. [Chains and sequences](./11.02.21-chains-and-sequences.md): fused loops, `Sequence<T>`, the order of transformations, `retain` and `sortBy`.
