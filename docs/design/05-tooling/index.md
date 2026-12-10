# 05 AI-native design and developer tooling

[Design documents](../00-intro.md)

This folder covers how Struck serves coding agents and developers: the source-level requirements, structured diagnostics, the semantic inspection interfaces, tests, and the command-line tools. AI-friendliness is a foundational design goal, not an optional editor feature. The language minimizes the token and reasoning cost of understanding, generating, modifying and verifying code.

**Architectural principle:** the compiler is the source of truth for agents. An agent never has to *infer* semantics from prose: the compiler knows whether a function allocates, whether a parameter is borrowed or owned, whether a loop vectorized, and which modules break when a public type changes. Struck exposes *that* knowledge through the versioned SAI interface ([04 §11.03](../04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md), [§13.06](./13.06-struck-agent-interface-sai.md)) rather than forcing agents to re-derive it from text.

Corollary: no AI-specific language syntax. The language gains nothing from agent-only features; its semantics, made observable, are the feature.

## §13 AI-native language design

- [§13.01 Source-level requirements](./13.01-source-level-requirements.md): the properties of the source language that keep it cheap to read and write.
- [§13.02 Semantic budget](./13.02-semantic-budget.md): the questions every new feature must answer.
- [§13.03 Machine-readable diagnostics](./13.03-machine-readable-diagnostics.md): what a diagnostic holds, its JSON form and the code prefixes.
- [§13.04 Semantic context and inspection API](./13.04-semantic-context-and-inspection-api.md): inspection commands, project context and the symbol graph.
- [§13.05 Performance inspection](./13.05-performance-inspection.md): the performance reports and `struck inspect performance`.
- [§13.06 Struck Agent Interface (SAI)](./13.06-struck-agent-interface-sai.md): the machine interface to the compiler and the priority of its features.
- [§13.07 Semantic diff and impact analysis](./13.07-semantic-diff-and-impact-analysis.md): what a change means, beyond the lines it touches.
- [§13.08 Verification contracts](./13.08-verification-contracts.md): compile-time assertions, tests, `assert` and reproducible results.
- [§13.09 Verification-oriented workflow](./13.09-verification-oriented-workflow.md): the checks that validate generated code.
- [§13.10 Documentation for LLM retrieval](./13.10-documentation-for-llm-retrieval.md): machine-readable documentation generated from compiler metadata.
- [§13.11 Advanced facilities](./13.11-advanced-and-distinctive-facilities.md): performance budgets, change plans, guided optimization, a syntax-tree interface and performance contracts in CI.
- [§13.12 AI integration level](./13.12-ai-integration-level.md): Struck's level of AI integration and its limits.

## §14 Debugging and developer tooling

- [§14 Debugging and developer tooling](./14.00-debugging-and-developer-tooling.md): debugging as a primary requirement, and the debugging capabilities.
- [§14.01 Command-line interface](./14.01-command-line-interface/index.md): every `struck` command, the project manifest, `struck build` and the language server.
- [§14.02 Ecosystem](./14.02-ecosystem.md): the tools the toolchain includes.
